//! Behaviour tests for items made public at new paths
//!.
//!
//! Each test imports an item through its new path and checks that the item
//! does what the library already does through the old path. A test reads
//! cells with `OptimizedBuffer::get` and compares them with a cell read
//! before the draw, or with the style it drew with.

use cellblit::buffer::{ClipRect, draw_hline, draw_vline};
use cellblit::input::{InputParser, MAX_CSI_LENGTH, MAX_DCS_LENGTH, ParseError};
use cellblit::{
    BlockGrid, BorderStyle, BoxOptions, BoxSides, BoxStyle, Cell, OptimizedBuffer, PixelBuffer,
    Rgba, Style, TitleAlign,
};

/// Copy every cell of `buf`, row by row.
fn snapshot(buf: &OptimizedBuffer) -> Vec<Cell> {
    let mut cells = Vec::new();
    for y in 0..buf.height() {
        for x in 0..buf.width() {
            cells.push(*buf.get(x, y).expect("cell in bounds"));
        }
    }
    cells
}

/// Cell `(x, y)` of a snapshot taken from a buffer `width` columns wide.
fn at(cells: &[Cell], width: u32, x: u32, y: u32) -> Cell {
    cells[(y * width + x) as usize]
}

/// Assert that cell `(x, y)` holds `ch` drawn in `fg`.
fn assert_drawn(buf: &OptimizedBuffer, x: u32, y: u32, ch: char, fg: Rgba) {
    let cell = buf.get(x, y).expect("cell in bounds");
    assert_eq!(cell.content.as_char(), Some(ch), "glyph at ({x}, {y})");
    assert_eq!(cell.fg, fg, "foreground at ({x}, {y})");
}

/// Assert that cell `(x, y)` equals the cell read before the draw.
fn assert_unchanged(buf: &OptimizedBuffer, before: &[Cell], x: u32, y: u32) {
    assert_eq!(
        *buf.get(x, y).expect("cell in bounds"),
        at(before, buf.width(), x, y),
        "cell ({x}, {y}) changed"
    );
}

#[test]
fn draw_hline_from_buffer_path_fills_a_run() {
    let mut buf = OptimizedBuffer::new(10, 3);
    let before = snapshot(&buf);
    draw_hline(&mut buf, 2, 1, 5, '-', Style::fg(Rgba::RED));

    for x in 2..7 {
        assert_drawn(&buf, x, 1, '-', Rgba::RED);
    }
    assert_unchanged(&buf, &before, 1, 1);
    assert_unchanged(&buf, &before, 7, 1);
    for x in 0..10 {
        assert_unchanged(&buf, &before, x, 0);
        assert_unchanged(&buf, &before, x, 2);
    }
}

#[test]
fn draw_vline_from_buffer_path_fills_a_column() {
    let mut buf = OptimizedBuffer::new(10, 3);
    let before = snapshot(&buf);
    let style = Style::fg(Rgba::RED);
    draw_vline(&mut buf, 4, 0, 2, '!', style);

    assert_drawn(&buf, 4, 0, '!', Rgba::RED);
    assert_drawn(&buf, 4, 1, '!', Rgba::RED);
    assert_unchanged(&buf, &before, 4, 2);
}

#[test]
fn draw_hline_from_buffer_path_stops_at_the_scissor() {
    let mut buf = OptimizedBuffer::new(10, 3);
    let before = snapshot(&buf);
    let style = Style::fg(Rgba::RED);
    buf.push_scissor(ClipRect::new(3, 0, 2, 3));
    draw_hline(&mut buf, 0, 1, 10, '-', style);

    for y in 0..3 {
        for x in 0..10 {
            if y == 1 && (x == 3 || x == 4) {
                assert_drawn(&buf, x, y, '-', Rgba::RED);
            } else {
                assert_unchanged(&buf, &before, x, y);
            }
        }
    }
}

/// Parse `input` with a fresh parser, so no state from an earlier input
/// changes the result.
fn parse_fresh(input: &[u8]) -> Result<usize, ParseError> {
    InputParser::new()
        .parse(input)
        .map(|(_, consumed)| consumed)
}

/// `prefix` followed by `count` copies of `byte`.
fn sequence(prefix: &[u8], byte: u8, count: usize) -> Vec<u8> {
    let mut bytes = prefix.to_vec();
    bytes.resize(prefix.len() + count, byte);
    bytes
}

#[test]
fn max_csi_length_is_the_limit_the_parser_enforces() {
    let under = sequence(b"\x1b[", b'0', MAX_CSI_LENGTH - 1);
    assert_eq!(parse_fresh(&under), Err(ParseError::Incomplete));

    let at_limit = sequence(b"\x1b[", b'0', MAX_CSI_LENGTH);
    assert_eq!(parse_fresh(&at_limit), Err(ParseError::SequenceTooLong));
}

#[test]
fn csi_under_the_limit_with_a_final_byte_is_not_too_long() {
    let mut input = sequence(b"\x1b[", b'9', MAX_CSI_LENGTH - 1);
    input.push(b'~');
    assert_ne!(parse_fresh(&input), Err(ParseError::SequenceTooLong));
}

#[test]
fn max_dcs_length_is_the_limit_the_parser_enforces() {
    let under = sequence(b"\x1bP", b'X', MAX_DCS_LENGTH - 1);
    assert_eq!(parse_fresh(&under), Err(ParseError::Incomplete));

    let at_limit = sequence(b"\x1bP", b'X', MAX_DCS_LENGTH);
    assert_eq!(parse_fresh(&at_limit), Err(ParseError::SequenceTooLong));
}

#[test]
fn dcs_under_the_limit_with_a_terminator_is_not_too_long() {
    let mut input = sequence(b"\x1bP", b'X', MAX_DCS_LENGTH - 1);
    input.extend_from_slice(b"\x1b\\");
    assert_ne!(parse_fresh(&input), Err(ParseError::SequenceTooLong));
}

/// Draw a 12x4 box with top and bottom sides only, titled `Hi`.
fn draw_titled_box(align: TitleAlign) -> (OptimizedBuffer, Vec<Cell>, BoxStyle) {
    let mut buf = OptimizedBuffer::new(12, 4);
    let before = snapshot(&buf);
    let box_style = BoxStyle::single(Style::fg(Rgba::RED));
    let mut options = BoxOptions::new(box_style.clone());
    options.sides = BoxSides {
        top: true,
        bottom: true,
        left: false,
        right: false,
    };
    options.title = Some("Hi".to_string());
    options.title_align = align;
    buf.draw_box_with_options(0, 0, 12, 4, options);
    (buf, before, box_style)
}

/// First column of row 0 that holds `H` followed by `i`.
fn title_column(buf: &OptimizedBuffer) -> u32 {
    (0..buf.width() - 1)
        .find(|&x| {
            buf.get(x, 0).and_then(|cell| cell.content.as_char()) == Some('H')
                && buf.get(x + 1, 0).and_then(|cell| cell.content.as_char()) == Some('i')
        })
        .expect("title on row 0")
}

#[test]
fn root_box_types_draw_a_titled_box() {
    let (left, left_before, box_style) = draw_titled_box(TitleAlign::Left);
    let (center, center_before, _) = draw_titled_box(TitleAlign::Center);

    for (buf, before) in [(&left, &left_before), (&center, &center_before)] {
        // No side meets the top or bottom, so the ends take no corner.
        assert_drawn(buf, 0, 0, box_style.horizontal, Rgba::RED);
        assert_drawn(buf, 0, 3, box_style.horizontal, Rgba::RED);
        assert_unchanged(buf, before, 0, 1);
        assert_unchanged(buf, before, 0, 2);
    }
    assert!(title_column(&center) > title_column(&left));
}

#[test]
fn root_border_style_reads_upstream_names() {
    let rounded = BorderStyle::from_name("rounded");
    assert_eq!(rounded, Some(BorderStyle::Rounded));
    assert_eq!(rounded.map(BorderStyle::as_str), Some("rounded"));
    assert_eq!(BorderStyle::from_name("dotted"), None);
}

/// Count the cells of an 8x2 sentinel buffer that `grid` changes when it
/// draws a 4x2 all-white image, and check that only row 0 changes.
fn cells_changed_by(grid: BlockGrid) -> usize {
    let mut pixels = PixelBuffer::new(4, 2);
    pixels.fill(Rgba::WHITE);

    let mut buf = OptimizedBuffer::new(8, 2);
    let sentinel = Cell::new('S', Style::fg(Rgba::RED).with_bg(Rgba::BLACK));
    for y in 0..2 {
        for x in 0..8 {
            buf.set(x, y, sentinel);
        }
    }
    buf.draw_block_buffer(0, 0, &pixels, grid);

    let mut changed = 0;
    for x in 0..8 {
        if *buf.get(x, 0).expect("cell in bounds") != sentinel {
            changed += 1;
        }
        assert_eq!(*buf.get(x, 1).expect("cell in bounds"), sentinel);
    }
    changed
}

#[test]
fn root_pixel_buffer_and_block_grid_set_cells_per_grid() {
    assert_eq!(cells_changed_by(BlockGrid::Quadrant), 2);
    assert_eq!(cells_changed_by(BlockGrid::Half), 4);
}
