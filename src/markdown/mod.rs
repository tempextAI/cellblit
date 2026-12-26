//! Markdown to terminal cell rendering.
//!
//! Converts CommonMark-compliant markdown input into styled terminal cells
//! using the `pulldown-cmark` parser. Always supports headings, paragraphs,
//! code blocks, lists, task lists, blockquotes, GFM tables and bare autolinks,
//! thematic breaks, and inline formatting (bold, italic, code, strikethrough,
//! links). [`MarkdownOptions`] selects the opt-in extensions: GitHub alerts,
//! smart punctuation, inline and display math, heading attributes,
//! superscript, subscript, wikilinks, footnotes, and a safe subset of HTML
//! (`<br>`, `<kbd>`, `<details>` with `<summary>`, and comments). It also
//! holds opt-in layout options for transcript-style output: blank rows
//! between blocks, soft breaks as spaces, quote bars, wrapped code lines,
//! task-list glyphs, and table header rules, cell padding, and word breaking.
//!
//! [`MarkdownRenderer::with_code_block_panel`] draws each code block on a
//! panel: every code row is filled to the right edge with the background of
//! [`MarkdownStyle::code_block`], and the fence language is drawn dimmed at
//! the right of the first row when it fits. It changes no row count, so a
//! document measures the same height with the panel on or off.

pub mod inline_hook;
pub mod renderer;

#[cfg(test)]
mod tests;

pub use inline_hook::{
    MarkdownInlineContext, MarkdownInlineHook, MarkdownInlineSpan, MarkdownTextLink,
};
pub use renderer::{
    DEFAULT_MAX_LINK_DESTINATION_BYTES, MarkdownOptions, MarkdownRenderer, MarkdownStyle,
    TaskMarkers, render_markdown, render_markdown_to_buffer, render_markdown_to_buffer_with_links,
    render_markdown_to_buffer_with_options, render_markdown_with_options,
};
