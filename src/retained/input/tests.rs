use super::{InputOptions, InputRenderable, TextareaOptions, TextareaRenderable};
use crate::buffer::OptimizedBuffer;
use crate::cell::CellContent;
use crate::retained::base::RenderableOptions;

mod basic;
mod extmarks;
mod options_and_keys;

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

fn input(width: u32, opts: InputOptions) -> InputRenderable {
    InputRenderable::new(
        "input",
        RenderableOptions {
            width: Some(width),
            ..Default::default()
        },
        opts,
    )
}

fn textarea(width: u32, height: u32, opts: TextareaOptions) -> TextareaRenderable {
    TextareaRenderable::new(
        "area",
        RenderableOptions {
            width: Some(width),
            height: Some(height),
            ..Default::default()
        },
        opts,
    )
}
