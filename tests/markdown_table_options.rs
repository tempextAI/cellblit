//! Behaviour tests for `MarkdownTableOptions` on a `MarkdownRenderable`.
//!
//! Each expected row comes from the meaning of the option: upstream's
//! documented behaviour and the flat table's flag, not from a run of the code.

#![cfg(feature = "markdown")]

use cellblit::buffer::{BorderStyle, OptimizedBuffer};
use cellblit::cell::CellContent;
use cellblit::retained::{
    MarkdownOptions, MarkdownRenderable, MarkdownTableOptions, MarkdownTableStyle, Renderable,
    RenderableOptions,
};
use cellblit::text::table_width::{TextTableColumnFitter, TextTableColumnWidthMode};
use cellblit::{MarkdownStyle, Rgba};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const TABLE: &str = "| Name | Value |\n|---|---|\n| a | 1 |\n";
const BUFFER_WIDTH: u32 = 30;
const BUFFER_HEIGHT: u32 = 12;
/// The row of the table's first line: the renderer leaves one blank row above.
const TOP: u32 = 1;

/// The rows a table renders to with `options`, blank rows left out.
fn rows(options: Option<MarkdownTableOptions>) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    rows_of(TABLE, options)
}

/// The rows `table` renders to with `options`, blank rows left out.
fn rows_of(
    table: &str,
    options: Option<MarkdownTableOptions>,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut md = MarkdownRenderable::new(
        "md",
        MarkdownOptions {
            content: table.to_string(),
            style: MarkdownStyle {
                margin: 0,
                ..MarkdownStyle::default()
            },
            ..MarkdownOptions::default()
        },
    );
    if let Some(options) = options {
        md.set_table_options(options);
    }
    let mut buffer = OptimizedBuffer::new(BUFFER_WIDTH, BUFFER_HEIGHT);
    md.render(&mut buffer, 0.0);
    let mut out = Vec::new();
    for y in 0..BUFFER_HEIGHT {
        let mut row = String::new();
        for x in 0..BUFFER_WIDTH {
            let ch = match buffer.get(x, y).map(|cell| cell.content) {
                Some(CellContent::Char(ch)) => ch,
                _ => ' ',
            };
            row.push(ch);
        }
        let row = row.trim_end().to_string();
        if !row.is_empty() {
            out.push(row);
        }
    }
    Ok(out)
}

fn expect(rows: &[String], wanted: &[&str]) -> TestResult {
    if rows != wanted {
        return Err(format!("rows {rows:#?}, wanted {wanted:#?}").into());
    }
    Ok(())
}

const PLAIN: [&str; 2] = ["Name│Value│", "a   │1    │"];

#[test]
fn unset_options_draw_the_flat_table() -> TestResult {
    expect(&rows(None)?, &PLAIN)
}

#[test]
fn default_table_options_draw_exactly_the_unset_rows() -> TestResult {
    let unset = rows(None)?;
    let default = rows(Some(MarkdownTableOptions::default()))?;
    expect(
        &default,
        &unset.iter().map(String::as_str).collect::<Vec<_>>(),
    )
}

#[test]
fn borders_off_removes_the_border_characters() -> TestResult {
    let options = MarkdownTableOptions {
        borders: Some(false),
        ..MarkdownTableOptions::default()
    };
    expect(&rows(Some(options))?, &["Name Value", "a    1"])
}

#[test]
fn outer_border_on_boxes_the_table() -> TestResult {
    let options = MarkdownTableOptions {
        outer_border: Some(true),
        ..MarkdownTableOptions::default()
    };
    expect(
        &rows(Some(options))?,
        &[
            "┌────┬─────┐",
            "│Name│Value│",
            "├────┼─────┤",
            "│a   │1    │",
            "└────┴─────┘",
        ],
    )
}

#[test]
fn outer_border_off_removes_only_the_outer_frame() -> TestResult {
    let options = MarkdownTableOptions {
        style: Some(MarkdownTableStyle::Grid),
        outer_border: Some(false),
        ..MarkdownTableOptions::default()
    };
    expect(
        &rows(Some(options))?,
        &[
            "────┬─────┐",
            "Name│Value│",
            "────┼─────┤",
            "a   │1    │",
            "────┴─────┘",
        ],
    )
}

#[test]
fn grid_style_boxes_the_table() -> TestResult {
    let options = MarkdownTableOptions {
        style: Some(MarkdownTableStyle::Grid),
        ..MarkdownTableOptions::default()
    };
    expect(
        &rows(Some(options))?,
        &[
            "┌────┬─────┐",
            "│Name│Value│",
            "├────┼─────┤",
            "│a   │1    │",
            "└────┴─────┘",
        ],
    )
}

#[test]
fn columns_style_draws_no_borders() -> TestResult {
    let options = MarkdownTableOptions {
        style: Some(MarkdownTableStyle::Columns),
        ..MarkdownTableOptions::default()
    };
    expect(&rows(Some(options))?, &["Name Value", "a    1"])
}

#[test]
fn columns_style_with_borders_on_boxes_the_table_as_borders_default_the_outer_edge() -> TestResult {
    let options = MarkdownTableOptions {
        style: Some(MarkdownTableStyle::Columns),
        borders: Some(true),
        ..MarkdownTableOptions::default()
    };
    expect(
        &rows(Some(options))?,
        &[
            "┌────┬─────┐",
            "│Name│Value│",
            "├────┼─────┤",
            "│a   │1    │",
            "└────┴─────┘",
        ],
    )
}

#[test]
fn cell_padding_x_sets_the_blank_columns_beside_each_separator() -> TestResult {
    let one = MarkdownTableOptions {
        cell_padding_x: Some(1),
        ..MarkdownTableOptions::default()
    };
    expect(&rows(Some(one))?, &["Name │ Value │", "a    │ 1     │"])?;
    let two = MarkdownTableOptions {
        cell_padding_x: Some(2),
        ..MarkdownTableOptions::default()
    };
    expect(
        &rows(Some(two))?,
        &["Name  │  Value  │", "a     │  1      │"],
    )
}

#[test]
fn cell_padding_x_widens_the_gap_of_a_borderless_table() -> TestResult {
    let options = MarkdownTableOptions {
        borders: Some(false),
        cell_padding_x: Some(1),
        ..MarkdownTableOptions::default()
    };
    expect(&rows(Some(options))?, &["Name   Value", "a      1"])
}

#[test]
fn setting_new_options_changes_what_is_drawn() -> TestResult {
    let mut md = MarkdownRenderable::from_content("md", TABLE, RenderableOptions::default());
    let before = md.table_options().clone();
    md.set_table_options(MarkdownTableOptions {
        borders: Some(false),
        ..MarkdownTableOptions::default()
    });
    if md.table_options() == &before {
        return Err("the options did not change".into());
    }
    let after = rows(Some(md.table_options().clone()))?;
    expect(&after, &["Name Value", "a    1"])
}

/// Natural column widths 20, 12 and 4: wider than the 27 cells left after the
/// three separators in a 30-cell buffer.
const WIDE: &str = "| aaaa bbbb cccc ddddd | eeee ffff gg | hhhh |\n|---|---|---|\n| x | y | z |\n";

fn width_options(
    width_mode: Option<TextTableColumnWidthMode>,
    column_fitter: Option<TextTableColumnFitter>,
) -> Option<MarkdownTableOptions> {
    Some(MarkdownTableOptions {
        width_mode,
        column_fitter,
        ..MarkdownTableOptions::default()
    })
}

#[test]
fn full_width_mode_grows_a_narrow_table_to_the_buffer() -> TestResult {
    // Natural widths 4 and 5; 28 cells are free after two separators. Upstream
    // gives each column 19 / 2 = 9 extra cells and the remainder, 1, to the
    // first column: widths 14 and 14.
    let wanted = [
        format!("Name{}│Value{}│", " ".repeat(10), " ".repeat(9)),
        format!("a{}│1{}│", " ".repeat(13), " ".repeat(13)),
    ];
    let wanted: Vec<&str> = wanted.iter().map(String::as_str).collect();
    let mode = Some(TextTableColumnWidthMode::Full);
    expect(&rows(width_options(mode, None))?, &wanted)?;
    // A fitter alone does not change the width mode.
    expect(
        &rows(width_options(None, Some(TextTableColumnFitter::Balanced)))?,
        &PLAIN,
    )
}

#[test]
fn content_width_mode_keeps_a_narrow_table_at_its_content() -> TestResult {
    let mode = Some(TextTableColumnWidthMode::Content);
    expect(&rows(width_options(mode, None))?, &PLAIN)
}

#[test]
fn balanced_fitter_shrinks_the_wide_columns_by_the_square_root_rule() -> TestResult {
    // Widths 20, 12, 4 into 27 cells. Upstream: the even share is 9, so the
    // floors are 9, 9, 4 and the shrinkable cells are 11, 3, 0. Shrinking 9
    // cells by square-root weights gives exact shares 5.91 and 3.09: whole
    // cells 5 and 3, and the last cell to the larger fraction. Widths 14, 9, 4.
    let wanted = [
        "aaaa bbbb cccc│eeee ffff│hhhh│",
        "ddddd         │gg       │    │",
        "x             │y        │z   │",
    ];
    let fitter = Some(TextTableColumnFitter::Balanced);
    expect(&rows_of(WIDE, width_options(None, fitter))?, &wanted)?;
    // The width mode does not change a table that is too wide.
    let mode = Some(TextTableColumnWidthMode::Full);
    expect(&rows_of(WIDE, width_options(mode, fitter))?, &wanted)
}

#[test]
fn proportional_fitter_and_content_mode_keep_the_default_rows_of_a_wide_table() -> TestResult {
    let unset = rows_of(WIDE, None)?;
    // The default shrink is not the balanced one.
    let balanced = rows_of(
        WIDE,
        width_options(None, Some(TextTableColumnFitter::Balanced)),
    )?;
    if unset == balanced {
        return Err("balanced rows equal the default rows".into());
    }
    let proportional = rows_of(
        WIDE,
        width_options(None, Some(TextTableColumnFitter::Proportional)),
    )?;
    let content = rows_of(
        WIDE,
        width_options(Some(TextTableColumnWidthMode::Content), None),
    )?;
    if proportional != unset || content != unset {
        return Err(format!(
            "unset {unset:#?}, proportional {proportional:#?}, content {content:#?}"
        )
        .into());
    }
    Ok(())
}

/// Each style's characters, written out from its definition in upstream's
/// `borderCharsToArray` order: top-left, top-right, bottom-left,
/// bottom-right, horizontal, vertical, top-T, bottom-T, left-T, right-T, cross.
const STYLE_CHARS: [(BorderStyle, [char; 11]); 4] = [
    (
        BorderStyle::Single,
        ['┌', '┐', '└', '┘', '─', '│', '┬', '┴', '├', '┤', '┼'],
    ),
    (
        BorderStyle::Double,
        ['╔', '╗', '╚', '╝', '═', '║', '╦', '╩', '╠', '╣', '╬'],
    ),
    (
        BorderStyle::Rounded,
        ['╭', '╮', '╰', '╯', '─', '│', '┬', '┴', '├', '┤', '┼'],
    ),
    (
        BorderStyle::Heavy,
        ['┏', '┓', '┗', '┛', '━', '┃', '┳', '┻', '┣', '┫', '╋'],
    ),
];

/// The boxed table of `TABLE` drawn with one style's characters.
fn boxed_rows(c: [char; 11]) -> Vec<String> {
    let [tl, tr, bl, br, h, v, tt, bt, lt, rt, x] = c;
    vec![
        format!("{tl}{h}{h}{h}{h}{tt}{h}{h}{h}{h}{h}{tr}"),
        format!("{v}Name{v}Value{v}"),
        format!("{lt}{h}{h}{h}{h}{x}{h}{h}{h}{h}{h}{rt}"),
        format!("{v}a   {v}1    {v}"),
        format!("{bl}{h}{h}{h}{h}{bt}{h}{h}{h}{h}{h}{br}"),
    ]
}

/// The table drawn into a buffer, so a test can read each cell's colour.
fn render_buffer(options: MarkdownTableOptions) -> OptimizedBuffer {
    let mut md = MarkdownRenderable::new(
        "md",
        MarkdownOptions {
            content: TABLE.to_string(),
            style: MarkdownStyle {
                margin: 0,
                ..MarkdownStyle::default()
            },
            ..MarkdownOptions::default()
        },
    );
    md.set_table_options(options);
    let mut buffer = OptimizedBuffer::new(BUFFER_WIDTH, BUFFER_HEIGHT);
    md.render(&mut buffer, 0.0);
    buffer
}

/// The foreground colour of the cell at (`x`, `y`).
fn fg_at(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<Rgba, Box<dyn std::error::Error>> {
    Ok(buffer
        .get(x, y)
        .ok_or_else(|| format!("no cell at {x},{y}"))?
        .fg)
}

fn same(label: &str, got: Rgba, wanted: Rgba) -> TestResult {
    if got != wanted {
        return Err(format!("{label}: colour {got:?}, wanted {wanted:?}").into());
    }
    Ok(())
}

fn different(label: &str, got: Rgba, other: Rgba) -> TestResult {
    if got == other {
        return Err(format!("{label}: colour {got:?} should differ from {other:?}").into());
    }
    Ok(())
}

#[test]
fn every_border_style_draws_the_frame_rules_and_separators() -> TestResult {
    for (style, chars) in STYLE_CHARS {
        let options = MarkdownTableOptions {
            outer_border: Some(true),
            border_style: Some(style),
            ..MarkdownTableOptions::default()
        };
        let got = rows(Some(options))?;
        let wanted = boxed_rows(chars);
        if got != wanted {
            return Err(format!("{style:?}: rows {got:#?}, wanted {wanted:#?}").into());
        }
    }
    Ok(())
}

#[test]
fn border_style_changes_the_separators_of_the_flat_table() -> TestResult {
    let options = MarkdownTableOptions {
        border_style: Some(BorderStyle::Double),
        ..MarkdownTableOptions::default()
    };
    expect(&rows(Some(options))?, &["Name║Value║", "a   ║1    ║"])
}

#[test]
fn border_style_single_keeps_the_default_characters() -> TestResult {
    let options = MarkdownTableOptions {
        border_style: Some(BorderStyle::Single),
        ..MarkdownTableOptions::default()
    };
    expect(&rows(Some(options))?, &PLAIN)
}

#[test]
fn border_colour_paints_the_border_cells_and_not_the_text() -> TestResult {
    let unset = render_buffer(MarkdownTableOptions {
        outer_border: Some(true),
        ..MarkdownTableOptions::default()
    });
    let text_fg = fg_at(&unset, 1, TOP + 1)?;
    let colour = Rgba::RED;
    different("test colour", colour, text_fg)?;
    let painted = render_buffer(MarkdownTableOptions {
        outer_border: Some(true),
        border_color: Some(colour),
        ..MarkdownTableOptions::default()
    });
    // The top rule, the header rule and the bottom rule.
    for y in [TOP, TOP + 2, TOP + 4] {
        for x in 0..12 {
            same(
                &format!("rule cell {x},{y}"),
                fg_at(&painted, x, y)?,
                colour,
            )?;
        }
    }
    // The header and body rows hold the left edge, a separator and the right
    // edge.
    for y in [TOP + 1, TOP + 3] {
        for x in [0, 5, 11] {
            same(&format!("bar {x},{y}"), fg_at(&painted, x, y)?, colour)?;
        }
    }
    // Text cells keep the colour they had with no border colour.
    for (x, y) in [(1, 2), (4, 2), (6, 2), (10, 2), (1, 4), (6, 4)] {
        same(
            &format!("text {x},{y}"),
            fg_at(&painted, x, y)?,
            fg_at(&unset, x, y)?,
        )?;
    }
    Ok(())
}

#[test]
fn border_colour_paints_the_separators_of_the_flat_table() -> TestResult {
    let colour = Rgba::GREEN;
    let painted = render_buffer(MarkdownTableOptions {
        border_color: Some(colour),
        ..MarkdownTableOptions::default()
    });
    let unset = render_buffer(MarkdownTableOptions::default());
    same("separator 4", fg_at(&painted, 4, TOP)?, colour)?;
    same("separator 10", fg_at(&painted, 10, TOP + 1)?, colour)?;
    same("text", fg_at(&painted, 0, TOP)?, fg_at(&unset, 0, TOP)?)
}

#[test]
fn unset_border_options_keep_every_character_and_colour() -> TestResult {
    let unset = render_buffer(MarkdownTableOptions {
        outer_border: Some(true),
        ..MarkdownTableOptions::default()
    });
    // A style alone changes characters, not colours: every cell keeps the
    // body colour that the text cells have.
    let styled = render_buffer(MarkdownTableOptions {
        outer_border: Some(true),
        border_style: Some(BorderStyle::Heavy),
        ..MarkdownTableOptions::default()
    });
    let body = fg_at(&unset, 1, TOP + 1)?;
    for y in TOP..=TOP + 4 {
        for x in 0..12 {
            same(&format!("unset {x},{y}"), fg_at(&unset, x, y)?, body)?;
            same(&format!("styled {x},{y}"), fg_at(&styled, x, y)?, body)?;
        }
    }
    expect(&rows(None)?, &PLAIN)
}
