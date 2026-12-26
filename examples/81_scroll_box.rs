//! Demo 81: Scroll Box — the retained scrollable container
//!
//! [`ScrollBoxRenderable`] holds a window onto a content area larger than
//! itself. Its children are positioned in *content* coordinates, so a child at
//! `top: 40` is on content row 40 whatever the view is showing; moving the
//! offset moves the window, not the children.
//!
//! The demo prints frames rather than animating, so what it shows can be read
//! and compared:
//!
//! 1. the same content at three offsets, with the scrollbar thumb tracking it
//! 2. a horizontal offset splitting a double-width grapheme at the edge
//! 3. sticky scroll following appended content, and stopping once the reader
//!    scrolls up
//!
//! Run with: cargo run --example `81_scroll_box`

use std::io;

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::retained::{
    Renderable, RenderableOptions, ScrollBoxOptions, ScrollBoxRenderable, ScrollbarVisibility,
    TextRenderable,
};
use opentui::{OptimizedBuffer, Rgba};

const HELP_TEXT: &str = "81_scroll_box - retained scrollable container demo

USAGE:
    81_scroll_box [OPTIONS]

OPTIONS:
    -h, --help    Print this help message and exit

The demo is deterministic and non-interactive: it renders frames headlessly
and prints them.
";

const VIEW_WIDTH: u32 = 32;
const VIEW_HEIGHT: u32 = 6;
const CONTENT_ROWS: u32 = 40;

fn main() -> io::Result<()> {
    if std::env::args()
        .skip(1)
        .any(|arg| arg == "-h" || arg == "--help")
    {
        print!("{HELP_TEXT}");
        return Ok(());
    }

    scrolling_a_long_list();
    clipping_a_wide_grapheme();
    following_appended_content();
    Ok(())
}

/// A viewport of six rows onto forty, at three offsets.
fn scrolling_a_long_list() {
    let mut scroll = ScrollBoxRenderable::new(
        "list",
        RenderableOptions {
            width: Some(VIEW_WIDTH),
            height: Some(VIEW_HEIGHT),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: VIEW_WIDTH - 1,
            content_height: CONTENT_ROWS,
            vertical_scrollbar: ScrollbarVisibility::Auto,
            scrollbar_color: Some(Rgba::WHITE),
            scrollbar_track_color: Some(Rgba::from_rgb_u8(90, 90, 90)),
            ..Default::default()
        },
    );

    for row in 0..CONTENT_ROWS {
        scroll.add(Box::new(TextRenderable::new(
            format!("row-{row}"),
            format!("{row:>3}  content row {row}"),
            RenderableOptions {
                top: row as i32,
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        )));
    }

    println!("== scrolling a 40-row content area through a 6-row window ==");
    println!(
        "viewport {}x{} after the scrollbar reserves a column, max offset {}",
        scroll.viewport_width(),
        scroll.viewport_height(),
        scroll.max_scroll_top()
    );

    for offset in [0, 17, scroll.max_scroll_top()] {
        scroll.set_scroll_top(offset);
        println!("\n-- scroll_top {offset} --");
        print_frame(&scroll, VIEW_WIDTH, VIEW_HEIGHT);
    }
}

/// A horizontal offset that lands mid-grapheme must not leave half a character
/// on screen. The buffer copy blanks the orphaned tail.
fn clipping_a_wide_grapheme() {
    let mut scroll = ScrollBoxRenderable::new(
        "wide",
        RenderableOptions {
            width: Some(10),
            height: Some(1),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 20,
            content_height: 1,
            vertical_scrollbar: ScrollbarVisibility::Never,
            ..Default::default()
        },
    );
    scroll.add(Box::new(TextRenderable::new(
        "cjk",
        "ab\u{4f60}\u{597d}\u{4e16}\u{754c}cd",
        RenderableOptions {
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    )));

    println!("\n== a double-width grapheme split by the viewport edge ==");
    for offset in [0, 1, 2, 3] {
        scroll.set_scroll_left(offset);
        let mut frame = OptimizedBuffer::new(10, 1);
        scroll.render_recursive(&mut frame, 0.0);
        println!("scroll_left {offset}: |{}|", row_text(&frame, 0));
    }
    println!(
        "offset 3 starts inside a wide character, so its tail is blank. Each wide\n\
         character's second cell is a continuation and prints as a space here."
    );
}

/// Sticky scroll is the streaming-log case.
fn following_appended_content() {
    let mut log = ScrollBoxRenderable::new(
        "log",
        RenderableOptions {
            width: Some(24),
            height: Some(3),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 24,
            content_height: 3,
            vertical_scrollbar: ScrollbarVisibility::Never,
            sticky_scroll: true,
            ..Default::default()
        },
    );

    println!("\n== sticky scroll follows the end, until the reader moves ==");
    for line in 0..8 {
        log.add(Box::new(TextRenderable::new(
            format!("line-{line}"),
            format!("log line {line}"),
            RenderableOptions {
                top: line,
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        )));
        log.set_content_size(24, (line + 1) as u32);
    }
    println!("after 8 appends, scroll_top {}:", log.scroll_top());
    print_frame(&log, 24, 3);

    log.set_scroll_top(2);
    for line in 8..12 {
        log.add(Box::new(TextRenderable::new(
            format!("line-{line}"),
            format!("log line {line}"),
            RenderableOptions {
                top: line,
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        )));
        log.set_content_size(24, (line + 1) as u32);
    }
    println!(
        "\nreader scrolled up to 2; after 4 more appends scroll_top is still {}:",
        log.scroll_top()
    );
    print_frame(&log, 24, 3);
}

fn print_frame(scroll: &ScrollBoxRenderable, width: u32, height: u32) {
    let mut frame = OptimizedBuffer::new(width, height);
    scroll.render_recursive(&mut frame, 0.0);
    for y in 0..height {
        println!("|{}|", row_text(&frame, y));
    }
}

fn row_text(buffer: &OptimizedBuffer, y: u32) -> String {
    (0..buffer.width())
        .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
            Some(CellContent::Char(c)) => c,
            _ => ' ',
        })
        .collect()
}
