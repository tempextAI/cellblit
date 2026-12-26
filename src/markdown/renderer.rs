//! Markdown rendering engine.
//!
//! Renders CommonMark input into [`OptimizedBuffer`] cells with configurable
//! styling for each markdown element type.

use crate::buffer::{BORDER_CHARS, BorderStyle, OptimizedBuffer};
use crate::cell::Cell;
use crate::color::Rgba;
use crate::highlight::{LineState, Theme, TokenizerRegistry};
use crate::link::LinkPool;
use crate::retained::{MarkdownTableOptions, MarkdownTableStyle};
use crate::style::{Style, TextAttributes};
use crate::text::table_width::{
    TextTableColumnFitter, TextTableColumnWidthMode, allocate_balanced_column_widths,
    allocate_proportional_column_widths_above_floors, expand_column_widths,
};
use crate::unicode::{
    allows_wrap_break_between, display_width, display_width_char, find_wrap_breaks,
    grapheme_indices, graphemes, text_width,
};
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, CowStr, Event, HeadingLevel, LinkType, Options,
    Parser, Tag, TagEnd,
};
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;
use unicase::UniCase;

/// Bullet drawn before an unordered list item.
const BULLET: char = '\u{2022}';

/// Marker drawn before the title of a `<details>` block when
/// [`MarkdownOptions::html_subset`] is set: a small triangle pointing down,
/// the sign of an open block, since a terminal shows every block open.
const SUMMARY_MARKER: &str = "\u{25be} ";

/// Longest tag, in bytes, that [`MarkdownOptions::html_subset`] reads as a
/// tag of its subset; a longer one draws as written. The limit bounds the
/// search for the `>` that ends a tag, so a line full of `<` takes linear
/// time.
const MAX_HTML_TAG_BYTES: usize = 256;

/// Tokenizers for fenced code blocks, built once and shared by every renderer.
///
/// Building the registry per render would cost seven tokenizer registrations
/// for every document, and the registry is immutable once built.
/// Whether the code block at `source` is a fence with no closing fence that
/// runs to the end of `markdown`.
fn fence_runs_open(markdown: &str, source: &Range<usize>) -> bool {
    markdown.get(source.end..).is_some_and(|rest| {
        rest.bytes()
            .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
    }) && markdown
        .get(source.clone())
        .is_some_and(crate::retained::markdown::fence_is_open)
}

fn tokenizers() -> &'static TokenizerRegistry {
    static REGISTRY: OnceLock<TokenizerRegistry> = OnceLock::new();
    REGISTRY.get_or_init(TokenizerRegistry::with_builtins)
}

/// Glyph drawn for a checked task-list item when
/// [`MarkdownOptions::task_list_glyphs`] is set.
const TASK_CHECKED: &str = "\u{2611}";

/// Glyph drawn for an unchecked task-list item when
/// [`MarkdownOptions::task_list_glyphs`] is set.
const TASK_UNCHECKED: &str = "\u{2610}";

/// Markers drawn for concealed task-list items (`MarkdownOptions.taskMarkers` /
/// `Markdown::task_markers` in upstream OpenTUI PR #2173).
///
/// The default draws `☐` for unchecked items and `☑` for checked items.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskMarkers {
    /// Text drawn for an unchecked task box (`- [ ]`).
    pub unchecked: String,
    /// Text drawn for a checked task box (`- [x]`).
    pub checked: String,
}

impl TaskMarkers {
    /// Build custom task-list markers for unchecked and checked items.
    #[must_use]
    pub fn new(unchecked: impl Into<String>, checked: impl Into<String>) -> Self {
        Self {
            unchecked: unchecked.into(),
            checked: checked.into(),
        }
    }
}

impl Default for TaskMarkers {
    fn default() -> Self {
        Self {
            unchecked: TASK_UNCHECKED.to_owned(),
            checked: TASK_CHECKED.to_owned(),
        }
    }
}

/// Bar drawn at the left of every row of a block quote when
/// [`MarkdownOptions::quote_bar`] is set.
const QUOTE_BAR: &str = "\u{2502}";

/// Columns one quote bar takes: the bar and the blank column after it.
const QUOTE_BAR_WIDTH: u32 = 2;

/// Parsing and layout options.
///
/// The parsing default matches upstream OpenTUI's `marked` configuration
/// (`gfm: true`): GFM tables, strikethrough, task lists, and bare autolinks.
/// The remaining extensions are opt-in so a migrated application keeps its
/// existing output.
///
/// The layout options (from [`block_spacing`](Self::block_spacing) on) change
/// how a parsed document is laid out in cells. Every default keeps the output
/// of earlier versions; set the fields a transcript or document view needs.
/// Build the struct with `..MarkdownOptions::default()` so that fields added
/// later do not break the build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkdownOptions {
    /// Recognize bare URLs, `www.` links, and email addresses (GFM autolinks).
    pub gfm_autolinks: bool,
    /// Replace ASCII punctuation with typographic characters.
    pub smart_punctuation: bool,
    /// Recognize GitHub alert blockquotes such as `> [!NOTE]`.
    pub alerts: bool,
    /// Recognize `$...$` and `$$...$$` math spans.
    ///
    /// The retained `MarkdownRenderable` also hands math to hooks built with
    /// `create_markdown_math_renderer`.
    pub math: bool,
    /// Honor explicit `{#id}` heading attributes.
    pub heading_attributes: bool,
    /// Recognize `^superscript^`.
    pub superscript: bool,
    /// Recognize `~subscript~`.
    pub subscript: bool,
    /// Recognize Obsidian-style `[[wikilinks]]`.
    pub wikilinks: bool,
    /// Recognize GFM footnotes: references such as `[^1]` and definitions
    /// such as `[^1]: Text.` at the start of a line.
    ///
    /// Footnotes are numbered from 1 in the order their labels first appear,
    /// as a reference or a definition. Labels are compared as the parser
    /// matches a reference to its definition, with Unicode case folding, so
    /// `[^a]` and `[^A]` share a number, and so do `[^ß]` and `[^SS]`. A
    /// reference draws as `[n]` in [`MarkdownStyle::link`], joined to the
    /// text before it; in a table cell a reference joined to a word takes
    /// that word's style, as any run joined to a word there does. A
    /// reference with no definition stays literal text, as GitHub draws it.
    ///
    /// A definition draws where it stands in the source, as a block that
    /// starts with `[n] ` in [`MarkdownStyle::list_bullet`]. Its wrapped
    /// rows, later paragraphs, and lists line up after that marker. A list,
    /// block quote, or code block that opens the definition starts on the
    /// marker's row. A table that opens it does too when
    /// [`block_spacing`](Self::block_spacing) or
    /// [`upstream_block_layout`](Self::upstream_block_layout) is set; with
    /// neither, a table always moves down one row before it starts, so it
    /// starts on the row below the marker. A definition that opens a list
    /// item stays on the item's row, after its marker.
    ///
    /// Only the first definition of a label takes the label's number. Every
    /// reference means that first definition, so a later definition of the
    /// same label (in any letter case) can never be reached; its marker draws
    /// as written, `[^label]: `, in [`MarkdownStyle::body`].
    ///
    /// Default: `false`, so `[^1]` and `[^1]:` draw as written.
    pub footnotes: bool,
    /// Draw a small, safe subset of the HTML in a document as what it means
    /// instead of as its tags:
    ///
    /// - `<br>` is a hard line break, as a line that ends in two spaces is,
    ///   with a blank row after it when
    ///   [`hard_break_blank_row`](Self::hard_break_blank_row) is set. The
    ///   break takes effect when more of its block is drawn, so a `<br>` at
    ///   the end of a block, or before a line break in the source, adds no
    ///   row of its own. In a table cell it only separates words.
    /// - Text between `<kbd>` and `</kbd>` draws in [`MarkdownStyle::code`],
    ///   as inline code does.
    /// - The text of a `<summary>` is the title of its `<details>` block: a
    ///   row of its own that starts with `▾ ` in
    ///   [`MarkdownStyle::list_bullet`], with the text in bold. A `<summary>`
    ///   with no text after it on its line takes its title from the next
    ///   text: a later line of its HTML block, or the next block when that
    ///   block is a paragraph, a heading, or HTML. Before any other block,
    ///   such as a list, a code block, or a table, the `<summary>` has no
    ///   title, and that block draws as it would without it. `<details>` and
    ///   `</details>` draw nothing and end a row that holds text. The
    ///   content of the block is always drawn: a terminal view cannot fold it.
    /// - Comments are dropped.
    /// - Every other tag draws as written.
    ///
    /// Tag names are compared without regard to letter case. The text of an
    /// HTML block, with the tags that draw as written, is laid out as the
    /// text of a paragraph is: each run of whitespace, indentation included,
    /// draws as one space, a line too wide for the view wraps between
    /// words, and [`gfm_autolinks`](Self::gfm_autolinks) applies. The
    /// spacing inside a `<pre>` block is therefore not kept. Each source
    /// line of an HTML block that draws anything ends its row, and the
    /// block is spaced as a paragraph is. A line or a block that draws
    /// nothing, such as a comment, takes no rows, so a list item or a
    /// footnote definition that starts with a comment draws the content
    /// after the comment on its marker's row, unless a blank source line
    /// follows the comment under
    /// [`upstream_block_layout`](Self::upstream_block_layout), which keeps
    /// that line as a gap.
    ///
    /// Default: `false`, so every tag and comment draws as written, as in
    /// earlier versions. The option is off by default because it changes
    /// what a document shows: comments disappear and tags no longer appear,
    /// which a view of a document's source, or a consumer that depends on
    /// the earlier output, does not expect.
    pub html_subset: bool,
    /// Leave one blank row between blocks: paragraphs, headings, lists, code
    /// blocks, block quotes, and tables.
    ///
    /// The row is added only between two blocks, never before the first or
    /// after the last, and a table or thematic break adds no blank row of its
    /// own on top of it. A thematic break takes the blank row before it but
    /// none after, and items of a tight list stay on adjacent rows.
    /// Default: `false`.
    pub block_spacing: bool,
    /// Lay out blocks as upstream OpenTUI's `MarkdownRenderable` (0.5.10)
    /// does, row for row:
    ///
    /// - Blank rows between blocks follow the source: each blank source line
    ///   gives one row, and blocks with no blank line between them touch.
    /// - Code blocks, tables, block quotes, and thematic breaks are separated
    ///   from their neighbours by one row even without a blank source line.
    /// - A list that follows its paragraph directly gets no blank row, and a
    ///   line that lazily continues the last list item returns to the margin.
    /// - Bullet items are marked `- `.
    /// - A table takes a rule row above and below its rows and a rule under
    ///   its header, so it fills the same rows as upstream's boxed table. The
    ///   characters and column widths stay this crate's own.
    ///
    /// This option takes precedence over [`block_spacing`](Self::block_spacing)
    /// and implies [`table_header_rule`](Self::table_header_rule).
    /// Default: `false`.
    pub upstream_block_layout: bool,
    /// Close a table's left edge: a `│` before the first column, and `┌`,
    /// `├`, `└` where the rules meet it, with the cell padding beside it.
    /// Upstream's grid table (`tableOptions={{ style: "grid" }}`) is boxed on
    /// all four sides; without this option the left edge stays open.
    /// Default: `false`.
    pub table_outer_border: bool,
    /// Join the lines of a paragraph with a space, as CommonMark renders a soft
    /// line break, instead of starting a new row at every source line break.
    /// Default: `false`.
    pub soft_break_as_space: bool,
    /// Leave a blank row after a hard line break (a line ending in two spaces
    /// or a backslash). With `false`, a hard break moves to the next row only.
    /// Default: `true`, the output of earlier versions.
    pub hard_break_blank_row: bool,
    /// Draw a bar (`│`) and a blank column at the left of every row of a block
    /// quote, one bar per level of nesting, in [`MarkdownStyle::quote_bar`].
    /// The quote's content moves right by two columns per level.
    /// Default: `false`.
    pub quote_bar: bool,
    /// Continue a code-block line that is wider than the view on the next row,
    /// breaking it between graphemes at the right edge, instead of cutting it
    /// off there. Every character, including whitespace, is kept.
    /// Default: `false`, the output of earlier versions.
    ///
    /// A chat or reply view, which has no horizontal scroll, should turn it
    /// on, or a long code line loses its end: build the options as
    /// `MarkdownOptions { wrap_code_blocks: true, ..MarkdownOptions::default() }`.
    /// A retained [`MarkdownRenderable`](crate::retained::MarkdownRenderable)
    /// takes the same options through `set_layout`.
    pub wrap_code_blocks: bool,
    /// Draw `☑` for a checked and `☐` for an unchecked task-list item, in
    /// [`MarkdownStyle::list_bullet`], instead of `[x] ` and `[ ] `.
    ///
    /// In a bullet list the glyph takes the place of the bullet; in a numbered
    /// list it follows the number. Default: `false`.
    pub task_list_glyphs: bool,
    /// Draw a rule under a table's header row: `─` across each column, with
    /// `┼` (or `┴` when the table has no body rows) under each column
    /// separator and `┤` (or `┘`) under the last one.
    /// Default: `false`.
    pub table_header_rule: bool,
    /// Draw a rule between a table's body rows, in the form of the header
    /// rule: `─` across each column, `┼` under each column separator, `┤`
    /// under the last one and `├` at a closed left edge. Each row then reads
    /// as its own outlined box. A table with one body row or none draws no
    /// extra rule. Default: `false`.
    pub table_row_rules: bool,
    /// Leave one blank column on each side of a table's column separators, so
    /// that the text of neighbouring cells never touches a separator.
    /// Default: `false`.
    pub table_cell_padding: bool,
    /// Break a word that is wider than its table column across rows, between
    /// graphemes and by display width, instead of cutting it off with `…`.
    ///
    /// Columns still shrink to the longest word first, so a word is broken
    /// only when the view cannot hold it whole. A single grapheme wider than
    /// its column is still cut off. Default: `false`.
    pub break_long_words_in_tables: bool,
    /// Draw an explicit link's destination after its label, as `label (url)`,
    /// the way upstream OpenTUI draws a concealed link. Every cell of the label
    /// and of ` (url)` carries the link. Autolinks already show their
    /// destination and get nothing added. Default: `false`.
    pub show_link_destinations: bool,
}

impl Default for MarkdownOptions {
    fn default() -> Self {
        Self {
            gfm_autolinks: true,
            smart_punctuation: false,
            alerts: false,
            math: false,
            heading_attributes: false,
            superscript: false,
            subscript: false,
            wikilinks: false,
            footnotes: false,
            html_subset: false,
            block_spacing: false,
            upstream_block_layout: false,
            table_outer_border: false,
            soft_break_as_space: false,
            hard_break_blank_row: true,
            quote_bar: false,
            wrap_code_blocks: false,
            task_list_glyphs: false,
            table_header_rule: false,
            table_row_rules: false,
            table_cell_padding: false,
            break_long_words_in_tables: false,
            show_link_destinations: false,
        }
    }
}

/// Longest link destination, in bytes, that
/// [`MarkdownRenderer::render_to_with_links`] registers unless the caller sets
/// another limit with [`MarkdownRenderer::with_max_link_destination_bytes`].
///
/// A link whose destination is longer keeps its link style but gets no link
/// ID, so one oversized destination cannot enlarge the link pool or the
/// terminal output of every frame that shows it.
pub const DEFAULT_MAX_LINK_DESTINATION_BYTES: usize = 2048;

/// Which of the three GFM autolink forms a word begins with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AutolinkKind {
    /// `scheme://...`: the text is the destination.
    Scheme,
    /// `www.example.com`: the destination is the text after `http://`.
    Www,
    /// `user@example.com`: the destination is the text after `mailto:`.
    Email,
}

/// The destination a GFM autolink points to, borrowing `link` without
/// allocating when it already carries a scheme.
fn autolink_destination_cow(link: &str, kind: AutolinkKind) -> Cow<'_, str> {
    match kind {
        AutolinkKind::Scheme => Cow::Borrowed(link),
        AutolinkKind::Www => Cow::Owned(format!("http://{link}")),
        AutolinkKind::Email => Cow::Owned(format!("mailto:{link}")),
    }
}

/// The destination a GFM autolink points to, as the GFM specification
/// defines it for each form.
fn autolink_destination(link: &str, kind: AutolinkKind) -> String {
    autolink_destination_cow(link, kind).into_owned()
}

/// `link` carrying the pool ID of `destination`, or `link` unchanged when the
/// destination is rejected by the pool, longer than `max_bytes`, or past
/// the largest ID a cell can hold.
///
/// The pool reuses the ID of a destination it already holds, so rendering the
/// same document again does not grow it.
fn link_with_destination(
    link: Style,
    pool: &mut LinkPool,
    destination: &str,
    max_bytes: usize,
) -> Style {
    if destination.len() > max_bytes {
        return link;
    }
    pool.try_intern_cell_link(destination)
        .map_or(link, |id| link.with_link(id))
}

/// Byte length and form of the GFM autolink at the start of `word`, if the
/// word begins with one.
///
/// GFM autolinks cover `scheme://...`, `www.example.com`, and bare email
/// addresses. Trailing sentence punctuation is excluded, and a closing bracket
/// is kept only when the link opened a matching one, so `see (https://x.com)`
/// links the URL without the parenthesis.
fn autolink_match(word: &str) -> Option<(usize, AutolinkKind)> {
    let has_scheme = word.find("://").is_some_and(|index| {
        let scheme = &word[..index];
        (2..=32).contains(&scheme.len())
            && scheme.starts_with(|ch: char| ch.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
    });
    let has_www = word
        .strip_prefix("www.")
        .is_some_and(|rest| rest.len() >= 3 && rest.contains('.'));
    let is_email = word.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty()
            && local
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '%' | '+' | '-'))
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
    });
    let kind = if has_scheme {
        AutolinkKind::Scheme
    } else if has_www {
        AutolinkKind::Www
    } else if is_email {
        AutolinkKind::Email
    } else {
        return None;
    };

    let mut end = word.len();
    while end > 0 {
        let ch = word[..end].chars().next_back()?;
        if matches!(ch, '?' | '!' | '.' | ',' | ':' | '*' | '_' | '~') {
            end -= ch.len_utf8();
        } else {
            break;
        }
    }
    for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
        while end > 0 && word[..end].ends_with(close) {
            let opens = word[..end].matches(open).count();
            let closes = word[..end].matches(close).count();
            if closes > opens {
                end -= close.len_utf8();
            } else {
                break;
            }
        }
    }
    (end > 0).then_some((end, kind))
}

/// Styling configuration for markdown elements.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkdownStyle {
    /// Style of level-1 heading text. Default: bold, foreground RGB (255, 107, 107).
    pub h1: Style,
    /// Style of level-2 heading text. Default: bold, foreground RGB (78, 205, 196).
    pub h2: Style,
    /// Style of heading text for levels 3 to 6. Default: foreground RGB
    /// (255, 230, 109).
    pub h3: Style,
    /// Style of paragraph, list and table text, and of table borders and rules.
    /// Default: white foreground.
    pub body: Style,
    /// Style merged over the current text style for strong (`**bold**`) text.
    /// Default: the bold attribute only.
    pub bold: Style,
    /// Style merged over the current text style for emphasized (`*italic*`)
    /// text. Default: the italic attribute only.
    pub italic: Style,
    /// Style of inline code spans and inline math. Default: foreground RGB
    /// (255, 140, 66).
    pub code: Style,
    /// Base style of code blocks and display math; its background also fills
    /// the panel set by [`MarkdownRenderer::with_code_block_panel`].
    /// Default: foreground RGB (149, 225, 211) on background RGB (30, 30, 46).
    pub code_block: Style,
    /// Token colors for fenced code blocks whose language has a tokenizer.
    ///
    /// Each token's theme style is merged over [`code_block`](Self::code_block).
    /// The default is [`Theme::dark`], the colors used before this field
    /// existed; a light terminal passes [`Theme::light`] or its own theme.
    pub code_theme: Theme,
    /// Style of block quote text; with the bold attribute added, also the
    /// style of an alert label such as `Note`. Default: foreground RGB
    /// (108, 108, 138).
    pub blockquote: Style,
    /// Style of the bar drawn beside a block quote when
    /// [`MarkdownOptions::quote_bar`] is set. Unused otherwise.
    pub quote_bar: Style,
    /// Style merged over the current text style for link labels, autolinks
    /// and footnote references. Default: underlined, foreground RGB
    /// (78, 205, 196).
    pub link: Style,
    /// Style of list markers (bullets, item numbers and task-list glyphs),
    /// footnote definition markers and the `<summary>` marker.
    /// Default: foreground RGB (255, 230, 109).
    pub list_bullet: Style,
    /// Character repeated across the row to draw a thematic break.
    /// Default: `─` (U+2500).
    pub rule_char: char,
    /// Style of the thematic break characters. Default: foreground RGB
    /// (74, 74, 106).
    pub rule_style: Style,
    /// Width, in cells, of the gap between the render origin and the left
    /// edge of the document body. A thematic break also stops this many columns
    /// before the right edge of the buffer. Default: 2.
    pub margin: u32,
    /// Color that [`render_markdown`] and [`render_markdown_with_options`]
    /// clear their scratch buffer to; [`render_markdown_to_buffer`] and
    /// [`MarkdownRenderer`] do not use it. Default: RGB (15, 18, 32).
    pub background: Rgba,
}

impl MarkdownStyle {
    /// Build a [`MarkdownStyle`] calibrated to the Genesis Dark Ink palette,
    /// avoiding red hues for non-error headings and accents.
    #[must_use]
    pub fn dark_ink() -> Self {
        Self {
            h1: Style::fg(Rgba::from_rgb_hex(0x3aa99f)).with_bold(),
            h2: Style::fg(Rgba::from_rgb_hex(0x5dc4ba)).with_bold(),
            h3: Style::fg(Rgba::from_rgb_hex(0xd0a215)).with_bold(),
            body: Style::fg(Rgba::from_rgb_hex(0xecebe4)),
            bold: Style::builder().bold().build(),
            italic: Style::builder().italic().build(),
            code: Style::fg(Rgba::from_rgb_hex(0xd0a215)),
            code_block: Style::fg(Rgba::from_rgb_hex(0xecebe4))
                .with_bg(Rgba::from_rgb_hex(0x171615)),
            code_theme: Theme::dark_ink(),
            blockquote: Style::fg(Rgba::from_rgb_hex(0x9c9a93)),
            quote_bar: Style::fg(Rgba::from_rgb_hex(0x343331)),
            link: Style::fg(Rgba::from_rgb_hex(0x5dc4ba)).with_underline(),
            list_bullet: Style::fg(Rgba::from_rgb_hex(0x3aa99f)),
            rule_char: '\u{2500}',
            rule_style: Style::fg(Rgba::from_rgb_hex(0x282725)),
            margin: 2,
            background: Rgba::from_rgb_hex(0x100f0f),
        }
    }

    /// Build a [`MarkdownStyle`] calibrated to the Genesis Light Paper palette,
    /// avoiding red hues for non-error headings and accents.
    #[must_use]
    pub fn light_paper() -> Self {
        Self {
            h1: Style::fg(Rgba::from_rgb_hex(0x2a8f86)).with_bold(),
            h2: Style::fg(Rgba::from_rgb_hex(0x1f746c)).with_bold(),
            h3: Style::fg(Rgba::from_rgb_hex(0xb87a0e)).with_bold(),
            body: Style::fg(Rgba::from_rgb_hex(0x181817)),
            bold: Style::builder().bold().build(),
            italic: Style::builder().italic().build(),
            code: Style::fg(Rgba::from_rgb_hex(0xb87a0e)),
            code_block: Style::fg(Rgba::from_rgb_hex(0x181817))
                .with_bg(Rgba::from_rgb_hex(0xefece5)),
            code_theme: Theme::light_paper(),
            blockquote: Style::fg(Rgba::from_rgb_hex(0x5b5954)),
            quote_bar: Style::fg(Rgba::from_rgb_hex(0xd5d2c8)),
            link: Style::fg(Rgba::from_rgb_hex(0x1f746c)).with_underline(),
            list_bullet: Style::fg(Rgba::from_rgb_hex(0x2a8f86)),
            rule_char: '\u{2500}',
            rule_style: Style::fg(Rgba::from_rgb_hex(0xe4e2da)),
            margin: 2,
            background: Rgba::from_rgb_hex(0xf7f6f2),
        }
    }

    /// Build a [`MarkdownStyle`] from a syntax `theme`, widget prose `text_fg`,
    /// and code-block panel background `code_bg` (upstream PRs #2177, #2180).
    ///
    /// Prose draws in `text_fg` over `theme.default_style()`'s background and
    /// attributes (inside blockquotes too). Unhighlighted code fences draw in
    /// `text_fg` over `code_bg` without the theme's `default` scope foreground
    /// or attributes.
    #[must_use]
    pub fn from_theme_and_text(theme: Theme, text_fg: Rgba, code_bg: Rgba) -> Self {
        let default_scope = theme.default_style();
        let defaults = Self::default();
        let body = Style {
            fg: Some(text_fg),
            bg: default_scope.bg,
            attributes: default_scope.attributes,
        };
        let blockquote = Style {
            fg: Some(text_fg),
            bg: default_scope.bg,
            attributes: defaults.blockquote.attributes | default_scope.attributes,
        };
        let code_block = Style::fg(text_fg).with_bg(code_bg);
        let list_bullet = Style {
            bg: defaults.list_bullet.bg.or(default_scope.bg),
            ..defaults.list_bullet
        };
        Self {
            body,
            blockquote,
            code_block,
            list_bullet,
            code_theme: theme,
            ..defaults
        }
    }

    /// Compute a deterministic, allocation-free 64-bit fingerprint over every
    /// rendering field of this style, including `quote_bar`, `margin`,
    /// `background`, and `code_theme`.
    ///
    /// Suitable as a consumer cache key without formatting [`Debug`] output.
    #[must_use]
    pub fn fingerprint(&self) -> u64 {
        use std::hash::Hasher as _;

        let Self {
            h1,
            h2,
            h3,
            body,
            bold,
            italic,
            code,
            code_block,
            code_theme,
            blockquote,
            quote_bar,
            link,
            list_bullet,
            rule_char,
            rule_style,
            margin,
            background,
        } = self;

        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        h1.hash_bits(&mut hasher);
        h2.hash_bits(&mut hasher);
        h3.hash_bits(&mut hasher);
        body.hash_bits(&mut hasher);
        bold.hash_bits(&mut hasher);
        italic.hash_bits(&mut hasher);
        code.hash_bits(&mut hasher);
        code_block.hash_bits(&mut hasher);
        code_theme.hash_fingerprint(&mut hasher);
        blockquote.hash_bits(&mut hasher);
        quote_bar.hash_bits(&mut hasher);
        link.hash_bits(&mut hasher);
        list_bullet.hash_bits(&mut hasher);
        hasher.write_u32(*rule_char as u32);
        rule_style.hash_bits(&mut hasher);
        hasher.write_u32(*margin);
        background.hash_bits(&mut hasher);
        hasher.finish()
    }
}

impl Default for MarkdownStyle {
    fn default() -> Self {
        Self {
            h1: Style::fg(Rgba::from_rgb_u8(255, 107, 107)).with_bold(),
            h2: Style::fg(Rgba::from_rgb_u8(78, 205, 196)).with_bold(),
            h3: Style::fg(Rgba::from_rgb_u8(255, 230, 109)),
            body: Style::fg(Rgba::WHITE),
            bold: Style::builder().bold().build(),
            italic: Style::builder().italic().build(),
            code: Style::fg(Rgba::from_rgb_u8(255, 140, 66)),
            code_block: Style::fg(Rgba::from_rgb_u8(149, 225, 211))
                .with_bg(Rgba::from_rgb_u8(30, 30, 46)),
            code_theme: Theme::dark(),
            blockquote: Style::fg(Rgba::from_rgb_u8(108, 108, 138)),
            quote_bar: Style::fg(Rgba::from_rgb_u8(108, 108, 138)),
            link: Style::fg(Rgba::from_rgb_u8(78, 205, 196)).with_underline(),
            list_bullet: Style::fg(Rgba::from_rgb_u8(255, 230, 109)),
            rule_char: '\u{2500}',
            rule_style: Style::fg(Rgba::from_rgb_u8(74, 74, 106)),
            margin: 2,
            background: Rgba::from_rgb_u8(15, 18, 32),
        }
    }
}

/// Draw `markdown` into `buffer` from row `y`, with [`MarkdownStyle::margin`]
/// measured from column `x`, using `style` and the default [`MarkdownOptions`].
///
/// Text wraps at the right edge of `buffer`, a code block line is cut off
/// there, and nothing is drawn below the last row of `buffer`. Returns the
/// buffer row below the last row the document takes.
pub fn render_markdown_to_buffer(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    markdown: &str,
    style: &MarkdownStyle,
) -> u32 {
    render_markdown_to_buffer_with_options(
        buffer,
        x,
        y,
        markdown,
        style,
        MarkdownOptions::default(),
    )
}

/// [`render_markdown_to_buffer`] with link destinations registered in `links`.
///
/// See [`MarkdownRenderer::render_to_with_links`] for which cells carry a link
/// ID and which destinations are registered. Use
/// [`MarkdownRenderer::with_options`] and that method to combine links with
/// parsing options or a different destination limit.
///
/// Link IDs are meaningful only in the pool that allocated them, so `links`
/// must be the pool of the renderer that presents `buffer`. When `buffer` is
/// [`Renderer::buffer`](crate::Renderer::buffer), both it and
/// [`Renderer::link_pool`](crate::Renderer::link_pool) borrow the renderer
/// mutably: move the pool out with `std::mem::take(renderer.link_pool())`,
/// render, and store it back with `*renderer.link_pool() = links`.
pub fn render_markdown_to_buffer_with_links(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    markdown: &str,
    style: &MarkdownStyle,
    links: &mut LinkPool,
) -> u32 {
    let mut renderer = MarkdownRenderer::new(style.clone());
    renderer.render_to_with_links(buffer, x, y, markdown, links)
}

/// [`render_markdown_to_buffer`] with explicit parsing extensions.
pub fn render_markdown_to_buffer_with_options(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    markdown: &str,
    style: &MarkdownStyle,
    options: MarkdownOptions,
) -> u32 {
    let mut renderer = MarkdownRenderer::with_options(style.clone(), options);
    renderer.render_to(buffer, x, y, markdown)
}

/// Draw `markdown` at `width` cells wide with the default [`MarkdownOptions`]
/// and return the cells of the rows it takes, row by row.
///
/// The document is drawn into a scratch buffer 100 rows high that is cleared
/// to [`MarkdownStyle::background`], so at most 100 rows are returned.
#[must_use]
pub fn render_markdown(width: u32, markdown: &str, style: &MarkdownStyle) -> Vec<Cell> {
    render_markdown_with_options(width, markdown, style, MarkdownOptions::default())
}

/// [`render_markdown`] with explicit parsing extensions.
#[must_use]
pub fn render_markdown_with_options(
    width: u32,
    markdown: &str,
    style: &MarkdownStyle,
    options: MarkdownOptions,
) -> Vec<Cell> {
    let mut buffer = OptimizedBuffer::new(width, 100);
    buffer.clear(style.background);
    let mut renderer = MarkdownRenderer::with_options(style.clone(), options);
    let rows = renderer.render_to(&mut buffer, 0, 0, markdown);
    let total = (rows.min(buffer.height()) as usize).saturating_mul(width as usize);
    buffer.cells()[..total.min(buffer.cells().len())].to_vec()
}
mod types;
use self::types::{
    CellWord, CodeBlockCapture, FootnoteFrame, FootnoteLabel, Grow, HtmlTag, QuoteBar, Summary,
    TableCapture, TableLook, TableRule, blank_line_after, break_wide_words, ends_summary_wait,
    html_comment_length, html_subset_tag, is_inline_tag, is_inline_tag_end, source_gap_rows,
    source_trailing_blank_rows,
};
pub(crate) use hook::{InlineHookCache, InlineHookConfig};
pub(crate) use streaming::EMPTY_DEFS_FINGERPRINT;
pub use types::MarkdownRenderer;
pub(crate) use types::{ClaimedBlock, ClaimedBlockRow, StreamBoundaryState, StreamTailReport};

mod api;
mod blocks;
mod hook;
mod inline;
mod layout;
mod raw;
mod streaming;
mod table_layout;

/// Cut `text` to `room` columns, ending with an ellipsis to show the cut.
fn clip_with_ellipsis(text: &str, room: u32) -> String {
    if room == 0 {
        return String::new();
    }
    let mut out = clip_prefix(text, room).to_owned();
    out.push('\u{2026}');
    out
}

/// The longest prefix of `text` that leaves one of `room` columns free for
/// the ellipsis [`clip_with_ellipsis`] appends.
fn clip_prefix(text: &str, room: u32) -> &str {
    let limit = room.saturating_sub(1);
    let mut used = 0u32;
    for (index, ch) in text.char_indices() {
        let width = u32::try_from(display_width_char(ch)).unwrap_or(u32::MAX);
        if used.saturating_add(width) > limit {
            return &text[..index];
        }
        used = used.saturating_add(width);
    }
    text
}
