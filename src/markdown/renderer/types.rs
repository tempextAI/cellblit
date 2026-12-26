use super::{
    Alignment, BORDER_CHARS, BorderStyle, Cell, Cow, Event, HashMap, MAX_HTML_TAG_BYTES,
    MarkdownOptions, MarkdownStyle, MarkdownTableOptions, OptimizedBuffer, Range, Rgba, Style, Tag,
    TagEnd, TaskMarkers, TextTableColumnFitter, TextTableColumnWidthMode, UniCase, display_width,
    grapheme_indices, text_width,
};

/// One word of table-cell content with the style it was captured under.
///
/// Words are the unit of wrapping: a word is never split across lines, so a
/// URL stays a single selectable/copyable run even in a narrow column. The
/// exception is [`MarkdownOptions::break_long_words_in_tables`], which breaks
/// a word wider than its column into pieces before wrapping.
#[derive(Clone, Debug)]
pub(super) struct CellWord {
    pub(super) text: String,
    pub(super) style: Style,
    pub(super) width: u32,
    /// Link ID of each run of `text`, as `(start byte, link ID)` in order, when
    /// the word was joined from pieces with different link IDs (for example
    /// `([label](url))`). Empty when `style` carries the link ID of the whole
    /// word, which is every word when no link pool is given.
    pub(super) link_runs: Vec<(usize, Option<u32>)>,
}

impl CellWord {
    /// Append `piece`, which has no whitespace before it in the source, to
    /// this word, recording a new link run when its link ID differs.
    pub(super) fn join(&mut self, piece: &str, piece_style: Style) {
        let current = self
            .link_runs
            .last()
            .map_or_else(|| self.style.attributes.link_id(), |&(_, id)| id);
        let joined = piece_style.attributes.link_id();
        if joined != current {
            if self.link_runs.is_empty() {
                self.link_runs.push((0, current));
            }
            self.link_runs.push((self.text.len(), joined));
        }
        self.text.push_str(piece);
        self.width = u32::try_from(display_width(&self.text)).unwrap_or(u32::MAX);
    }

    /// The word's style with the link ID of the run that covers byte `at`.
    pub(super) fn style_at(&self, at: usize) -> Style {
        let id = self
            .link_runs
            .iter()
            .take_while(|&&(start, _)| start <= at)
            .last()
            .map_or_else(|| self.style.attributes.link_id(), |&(_, id)| id);
        let attributes = id.map_or_else(
            || self.style.attributes.clear_link_id(),
            |id| self.style.attributes.with_link_id(id),
        );
        Style {
            attributes,
            ..self.style
        }
    }

    /// Draw `shown`, a prefix of this word's text, at `(x, y)`, one draw per
    /// link run so each run's cells carry that run's link ID. Returns the
    /// column after the last drawn run.
    pub(super) fn draw_runs(
        &self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        shown: &str,
    ) -> u32 {
        let mut column = x;
        for (index, &(start, _)) in self.link_runs.iter().enumerate() {
            let end = self
                .link_runs
                .get(index.saturating_add(1))
                .map_or(shown.len(), |&(next, _)| next.min(shown.len()));
            let Some(run) = shown.get(start..end) else {
                break;
            };
            if run.is_empty() {
                continue;
            }
            if column < buffer.width() && y < buffer.height() {
                buffer.draw_text(column, y, run, self.style_at(start));
            }
            column = column.saturating_add(u32::try_from(display_width(run)).unwrap_or(u32::MAX));
        }
        column
    }

    /// The bytes `start..end` of this word as a word of their own, keeping
    /// the link ID of every run they cover.
    pub(super) fn piece(&self, start: usize, end: usize) -> Self {
        let text = self.text.get(start..end).unwrap_or_default().to_owned();
        let mut link_runs: Vec<(usize, Option<u32>)> = Vec::new();
        for (index, &(run_start, id)) in self.link_runs.iter().enumerate() {
            let run_end = self
                .link_runs
                .get(index.saturating_add(1))
                .map_or(self.text.len(), |&(next, _)| next);
            if run_end > start && run_start < end {
                link_runs.push((run_start.max(start) - start, id));
            }
        }
        // One run means one link ID for the whole piece, which the style
        // carries on its own.
        if link_runs.len() < 2 {
            link_runs.clear();
        }
        Self {
            width: text_width(&text),
            text,
            style: self.style_at(start),
            link_runs,
        }
    }

    /// Append this word to `out` as pieces at most `width` columns wide,
    /// broken between graphemes. A grapheme wider than `width` becomes a
    /// piece of its own.
    pub(super) fn push_pieces(&self, width: u32, out: &mut Vec<Self>) {
        let mut start = 0usize;
        let mut used = 0u32;
        for (index, grapheme) in grapheme_indices(&self.text) {
            let grapheme_width = text_width(grapheme);
            if used > 0 && used.saturating_add(grapheme_width) > width {
                out.push(self.piece(start, index));
                start = index;
                used = 0;
            }
            used = used.saturating_add(grapheme_width);
        }
        if start < self.text.len() {
            out.push(self.piece(start, self.text.len()));
        }
    }
}

/// `words` with every word wider than `width` broken into pieces that fit,
/// borrowed unchanged when no word needs breaking.
///
/// Each piece but the last fills its line, so the wrapping that follows puts
/// every piece on a row of its own and no space is drawn inside the word.
pub(super) fn break_wide_words(words: &[CellWord], width: u32) -> Cow<'_, [CellWord]> {
    if words.iter().all(|word| word.width <= width) {
        return Cow::Borrowed(words);
    }
    let mut broken = Vec::with_capacity(words.len());
    for word in words {
        if word.width <= width {
            broken.push(word.clone());
        } else {
            word.push_pieces(width, &mut broken);
        }
    }
    Cow::Owned(broken)
}

/// Blank rows represented by trailing line endings in one parser block range.
///
/// A block's own closing line ending finishes its content. Each further line
/// ending is one source blank row, so `"one\n\n"` contributes one row and
/// `"one\n\n\n\n"` contributes three.
pub(super) fn source_trailing_blank_rows(source: &str) -> u32 {
    let mut line_endings = 0u32;
    for byte in source.as_bytes().iter().rev() {
        match *byte {
            b'\n' => line_endings = line_endings.saturating_add(1),
            b'\r' | b' ' | b'\t' => {}
            _ => break,
        }
    }
    line_endings.saturating_sub(1)
}

/// Whether a blank source line follows the range, inside it or after it.
pub(super) fn blank_line_after(markdown: &str, source: &Range<usize>) -> bool {
    let rest = markdown.get(source.end..).unwrap_or_default();
    let gap = rest
        .len()
        .saturating_sub(rest.trim_start_matches([' ', '\t', '\r', '\n']).len());
    markdown
        .get(source.start..source.end.saturating_add(gap))
        .is_some_and(|text| source_trailing_blank_rows(text) > 0)
}

/// Blank source lines between two parser ranges (CommonMark ASCII whitespace only).
pub(super) fn source_gap_rows(source: &str) -> u32 {
    u32::try_from(
        source
            .split_inclusive('\n')
            .filter(|line| {
                line.bytes()
                    .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
            })
            .count(),
    )
    .unwrap_or(u32::MAX)
}

/// What one footnote label has been given in a render.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FootnoteLabel {
    /// The label's number.
    pub(super) number: usize,
    /// True once a definition of the label has been drawn.
    pub(super) defined: bool,
}

/// An open footnote definition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FootnoteFrame {
    /// Indent to return to when the definition ends.
    pub(super) return_indent: u32,
    /// Column after the definition's marker: where its body starts and where
    /// its lists put their markers.
    pub(super) body_column: u32,
    /// Row and column of the cursor just after the marker, or `None` when no
    /// marker was drawn. While the cursor is still there, the first block of
    /// the definition shares the marker's row.
    pub(super) body_start: Option<(u32, u32)>,
    /// Lists open when the definition started.
    pub(super) lists: usize,
    /// Quote bars open when the definition started.
    pub(super) bars: usize,
}

/// One tag of the subset that [`MarkdownOptions::html_subset`] draws as
/// something other than its source text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HtmlTag {
    /// `<br>`, `<br/>`, or `</br>`, which browsers also read as a break.
    Break,
    /// `<kbd>`, or `</kbd>` when `closing`.
    Kbd { closing: bool },
    /// `<details>` or `</details>`.
    Details,
    /// `<summary>`, or `</summary>` when `closing`.
    Summary { closing: bool },
    /// `<kbd/>` or `<summary/>`: a tag that closes itself and so holds
    /// nothing. It draws nothing and changes nothing.
    Empty,
}

/// State of the open `<summary>` under [`MarkdownOptions::html_subset`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Summary {
    /// Opened, with no title text drawn yet.
    Waiting,
    /// The title marker is drawn; `indent` is the indent to return to when
    /// the title ends.
    Title { indent: u32 },
}

/// The tag of the subset at the start of `text`, which starts with `<`, and
/// its length in bytes, or `None` when `text` does not start with one.
///
/// A tag is `<` or `</`, one of the names `br`, `kbd`, `details`, and
/// `summary` in any letter case, and everything up to the first `>` outside
/// a quoted attribute value, within [`MAX_HTML_TAG_BYTES`].
pub(super) fn html_subset_tag(text: &str) -> Option<(usize, HtmlTag)> {
    let bytes = text.as_bytes();
    let closing = bytes.get(1) == Some(&b'/');
    let name_start = if closing { 2 } else { 1 };
    let name_length = bytes
        .get(name_start..)?
        .iter()
        .take_while(|byte| byte.is_ascii_alphanumeric())
        .count();
    let name_end = name_start.saturating_add(name_length);
    let name = text.get(name_start..name_end)?;
    if !matches!(
        bytes.get(name_end),
        Some(b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r')
    ) {
        return None;
    }
    let is = |known: &str| name.eq_ignore_ascii_case(known);
    if !(is("br") || is("kbd") || is("details") || is("summary")) {
        return None;
    }
    let window = bytes.get(..bytes.len().min(MAX_HTML_TAG_BYTES))?;
    let mut quote = None;
    for (index, &byte) in window.iter().enumerate().skip(name_end) {
        match quote {
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b'>' => {
                let self_closing = index
                    .checked_sub(1)
                    .and_then(|before| bytes.get(before))
                    .is_some_and(|&before| before == b'/');
                let tag = if is("br") {
                    HtmlTag::Break
                } else if is("details") {
                    HtmlTag::Details
                } else if self_closing {
                    HtmlTag::Empty
                } else if is("kbd") {
                    HtmlTag::Kbd { closing }
                } else {
                    HtmlTag::Summary { closing }
                };
                return Some((index.saturating_add(1), tag));
            }
            None => {}
        }
    }
    None
}

/// Length in bytes of the comment at the start of `text`, which starts with
/// `<!--`, or `None` when the comment does not end in `text`.
///
/// `<!-->` and `<!--->` are complete, empty comments, as CommonMark reads
/// them.
pub(super) fn html_comment_length(text: &str) -> Option<usize> {
    let body = text.strip_prefix("<!--")?;
    if body.starts_with('>') {
        return Some(5);
    }
    if body.starts_with("->") {
        return Some(6);
    }
    body.find("-->").map(|end| end.saturating_add(7))
}

/// True for a tag that opens inside a block, such as emphasis or a link.
/// Every other tag starts a block or a part of one.
pub(super) const fn is_inline_tag(tag: &Tag<'_>) -> bool {
    matches!(
        tag,
        Tag::Emphasis
            | Tag::Strong
            | Tag::Strikethrough
            | Tag::Superscript
            | Tag::Subscript
            | Tag::Link { .. }
            | Tag::Image { .. }
    )
}

/// True for the end of a tag that [`is_inline_tag`] accepts.
pub(super) const fn is_inline_tag_end(tag: TagEnd) -> bool {
    matches!(
        tag,
        TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::Link
            | TagEnd::Image
    )
}

/// True for an event after which a `<summary>` that waits for its title,
/// under [`MarkdownOptions::html_subset`], can no longer get one. The title
/// comes from text, so only the start and the end of a paragraph, a
/// heading, or HTML keep the wait. Every other block boundary ends it, as
/// does a thematic break: a list, a block quote, a code block, or a table
/// that follows leaves the `<summary>` without a title.
pub(super) const fn ends_summary_wait(event: &Event<'_>) -> bool {
    match event {
        Event::Start(Tag::Paragraph | Tag::Heading { .. } | Tag::HtmlBlock)
        | Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::HtmlBlock) => false,
        Event::Start(tag) => !is_inline_tag(tag),
        Event::End(tag_end) => !is_inline_tag_end(*tag_end),
        Event::Rule => true,
        _ => false,
    }
}

/// How one table is drawn: the layout flags with the table options applied.
#[derive(Clone, Copy, Debug)]
pub(super) struct TableLook {
    /// Close the left edge with a `│` and corner glyphs.
    pub(super) outer: bool,
    /// Draw `│` between and after the columns.
    pub(super) vertical: bool,
    /// Draw the rule under the header row.
    pub(super) header_rule: bool,
    /// Draw the rules above and below the rows.
    pub(super) frame_rules: bool,
    /// Draw a rule between body rows.
    pub(super) row_rules: bool,
    /// Blank columns on each side of a separator.
    pub(super) padding: u32,
    /// Set `width_mode`: `Full` grows a narrow table to the space.
    pub(super) width_mode: Option<TextTableColumnWidthMode>,
    /// Set `column_fitter`: `Balanced` shrinks a wide table by upstream's
    /// balanced rule.
    pub(super) column_fitter: Option<TextTableColumnFitter>,
    /// The border characters, in upstream's `borderCharsToArray` order. The
    /// single style unless `border_style` is set.
    pub(super) chars: [char; 11],
    /// Set `border_color`: the foreground colour of the border cells.
    pub(super) border_color: Option<Rgba>,
}

impl TableLook {
    /// Index of each glyph in [`chars`](Self::chars).
    pub(super) const TOP_LEFT: usize = 0;
    pub(super) const TOP_RIGHT: usize = 1;
    pub(super) const BOTTOM_LEFT: usize = 2;
    pub(super) const BOTTOM_RIGHT: usize = 3;
    pub(super) const HORIZONTAL: usize = 4;
    pub(super) const VERTICAL: usize = 5;
    pub(super) const TOP_T: usize = 6;
    pub(super) const BOTTOM_T: usize = 7;
    pub(super) const LEFT_T: usize = 8;
    pub(super) const RIGHT_T: usize = 9;
    pub(super) const CROSS: usize = 10;

    /// The characters of `style`; each entry is the first code point of the
    /// style's string, as upstream's `customBorderChars` takes it.
    pub(super) fn chars_of(style: BorderStyle) -> [char; 11] {
        let set = BORDER_CHARS.for_style(style);
        let first = |text: &str| text.chars().next().unwrap_or(' ');
        [
            first(&set.top_left),
            first(&set.top_right),
            first(&set.bottom_left),
            first(&set.bottom_right),
            first(&set.horizontal),
            first(&set.vertical),
            first(&set.top_t),
            first(&set.bottom_t),
            first(&set.left_t),
            first(&set.right_t),
            first(&set.cross),
        ]
    }

    /// A border cell: `glyph` in the body style, with the border colour as
    /// its foreground when one is set.
    pub(super) fn border_cell(&self, glyph: usize, body: Style) -> Cell {
        let style = self.border_color.map_or(body, |color| Style {
            fg: Some(color),
            ..body
        });
        Cell::new(self.chars[glyph], style)
    }
}

/// Where a horizontal table rule sits, which decides its junction glyphs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TableRule {
    /// Above the first row: `┬` between columns, `┐` at the end.
    Top,
    /// Between rows: `┼` and `┤`.
    Middle,
    /// Below the last row: `┴` and `┘`.
    Bottom,
}

/// Table content collected while parsing, before anything is drawn.
///
/// Column widths cannot be known until the last row has been parsed, so cells
/// are captured first and the whole table is drawn at once when it ends.
#[derive(Debug, Default)]
pub(super) struct TableCapture {
    pub(super) alignments: Vec<Alignment>,
    /// Rows, each holding one word list per cell.
    pub(super) rows: Vec<Vec<Vec<CellWord>>>,
    /// True when the next captured text continues the previous word because no
    /// whitespace separated them (for example `` `code`suffix ``).
    pub(super) join_next: bool,
}

/// A code block collected while parsing, before anything is drawn.
///
/// A code block's line structure is part of its meaning, so its text is
/// gathered whole and drawn one source line per buffer row when the block
/// ends, rather than being flowed like a paragraph.
#[derive(Debug, Default)]
pub(super) struct CodeBlockCapture {
    /// The fence info string (`rs,ignore`), empty for an indented block.
    pub(super) info: String,
    pub(super) text: String,
}

/// Rows reserved for a retained renderable that replaces one source block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimedBlock {
    pub(crate) source: Range<usize>,
    pub(crate) margin_top: u32,
    pub(crate) height: u32,
    pub(crate) margin_bottom: u32,
    /// The child takes the rows the flat draw gives its block: true for a
    /// child the widget built, false for a render-node hook's child, which
    /// gets no rows after it.
    pub(crate) tracks_margin: bool,
}

/// Row assigned to one claimed block during the flat markdown pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimedBlockRow {
    pub(crate) source: Range<usize>,
    pub(crate) row: u32,
    /// Left edge of the block, relative to the render origin: the body
    /// margin, so a hosted block lines up with the text around it.
    pub(crate) column: u32,
}

/// Inter-block layout state captured at a settled top-level block boundary so
/// subsequent streaming appends can parse only `&markdown[settled..]` when the
/// settled block cannot merge backwards with later text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamBoundaryState {
    pub(crate) gap_pending: bool,
    pub(crate) source_gap_rows: u32,
    pub(crate) source_block_seen: bool,
    pub(crate) source_cursor: usize,
    pub(crate) source_gap_fixed: bool,
    pub(crate) quote_bar_row: Option<u32>,
    /// True when `&markdown[settled..]` can be parsed independently without
    /// reparsing the prefix (no backward block merge, no HTML summary wait, no
    /// footnote numbering).
    pub(crate) tail_isolated: bool,
}

/// Result of one incremental streaming tail draw on [`MarkdownRenderer`].
#[derive(Debug, Default)]
pub struct StreamTailReport {
    /// Rounded top-level block end where tail drawing started (at or before `from_byte`).
    pub(crate) start: usize,
    /// Rounded top-level block end at or before the line scanner's `scanner_boundary`.
    pub(crate) settled: usize,
    /// Exact buffer row below the last newly settled block when `settled > start`.
    pub(crate) settled_row: u32,
    /// Number of leading entries in `block_rows` that belong to `start..settled`.
    pub(crate) settled_block_count: usize,
    /// Inter-block layout state at `settled`, when `settled > 0`.
    pub(crate) settled_state: Option<StreamBoundaryState>,
    /// Buffer row below the last row the document takes (full layout height).
    pub(crate) rows: u32,
    /// Largest end byte offset of any link reference definition or footnote definition in the text.
    pub(crate) last_def_end: usize,
    /// Deterministic fingerprint of all link reference and footnote definitions in the text.
    pub(crate) defs_fingerprint: u64,
    /// Row ranges (`start..end`) of each top-level block drawn in the tail, in order.
    pub(crate) block_rows: Vec<Range<u32>>,
}

/// One open list level on [`MarkdownRenderer::list_stack`].
#[derive(Clone, Copy, Debug)]
pub(super) struct ListLevel {
    /// `Some(n)` for an ordered list whose next item is numbered `n`; `None`
    /// for an unordered list.
    pub(super) next_number: Option<u64>,
    /// Minimum digit width for right-aligned ordered list numbers when
    /// `upstream_block_layout` is enabled (`0` for unpadded).
    pub(super) number_width: usize,
    /// Leftmost column for this list's item markers.
    pub(super) base_column: u32,
}

/// Draws a Markdown document into an [`OptimizedBuffer`] with a
/// [`MarkdownStyle`] and [`MarkdownOptions`].
///
/// A renderer can draw any number of documents; each render resets the
/// layout state that the previous one left.
pub struct MarkdownRenderer {
    pub(super) style: MarkdownStyle,
    pub(super) options: MarkdownOptions,
    /// Depth of open `Link` tags, so a bare URL that is already inside an
    /// explicit link is not autolinked a second time.
    pub(super) link_depth: u32,
    pub(super) current_style: Style,
    pub(super) inline_styles: Vec<Style>,
    pub(super) current_x: u32,
    pub(super) current_y: u32,
    /// Column the caller asked to render at. Every left edge is measured from
    /// here, so the same document renders identically at any origin.
    pub(super) origin_x: u32,
    /// First column past the right edge of the drawable area (absolute).
    pub(super) right_edge: u32,
    /// Column that continuation lines return to: the left edge of the block
    /// being written, so a wrapped list item stays under its own text.
    pub(super) indent: u32,
    /// One entry per open list.
    pub(super) list_stack: Vec<ListLevel>,
    /// True when something has been painted on the current row.
    pub(super) line_used: bool,
    /// True when the source had whitespace before the next word to draw, so
    /// adjacent inline runs with no whitespace between them (an escaped char,
    /// `text**bold**`, `` `code` ``) are not given a spurious space. pulldown-
    /// cmark splits such runs into separate `Text` events with no whitespace
    /// between them; position alone cannot tell them from whitespace-separated
    /// words.
    pub(super) pending_space: bool,
    /// The style that was current when [`pending_space`](Self::pending_space)
    /// became true. The space belongs to the text before it, so a link or
    /// other inline style that opens after the space does not reach it
    ///.
    pub(super) pending_space_style: Style,
    /// One entry per open link: the destination to draw after the label
    /// when [`MarkdownOptions::show_link_destinations`] is set, or `None`
    /// for autolinks and when the option is off.
    pub(super) link_destinations: Vec<Option<String>>,
    /// Set while a GFM table is being parsed; drawing is deferred until it ends.
    pub(super) table: Option<TableCapture>,
    /// Set while a code block is being parsed; drawing is deferred until it ends.
    pub(super) code: Option<CodeBlockCapture>,
    /// Longest link destination, in bytes, that gets a link ID.
    pub(super) max_link_destination_bytes: usize,
    /// True when code blocks are drawn on a full-width panel of the code
    /// block background, with the fence language on the first row.
    pub(super) code_block_panel: bool,
    /// True when a fenced code block whose closing fence is missing is
    /// drawn without token colours.
    pub(super) plain_open_fence: bool,
    /// True when fenced code blocks with an unrecognized non-plain language
    /// tag fall back to [`UniversalTokenizer`](crate::highlight::UniversalTokenizer).
    pub(super) universal_code_fallback: bool,
    /// Table options set by [`with_table_options`](Self::with_table_options).
    pub(super) table_options: MarkdownTableOptions,
    /// Custom concealed task-list markers set by
    /// [`with_task_markers`](Self::with_task_markers).
    pub(super) task_markers: Option<TaskMarkers>,
    /// Open explicit link URLs for inline hook span metadata.
    pub(super) active_link_urls: Vec<String>,
    /// Active inline span capture for the current prose block or table cell.
    pub(super) prose_capture: Option<super::hook::ProseCapture>,
    /// True when a block has ended and [`MarkdownOptions::block_spacing`]
    /// asks for a blank row before the next one.
    pub(super) gap_pending: bool,
    /// Source-derived blank rows before the next block when
    /// [`MarkdownOptions::upstream_block_layout`] is set.
    pub(super) source_gap_rows: u32,
    /// True after the first source block has closed.
    pub(super) source_block_seen: bool,
    /// Nesting depth of open lists in source-spacing mode.
    pub(super) source_list_depth: u32,
    /// Furthest source byte considered for block spacing.
    pub(super) source_cursor: usize,
    /// True when a separated block fixed the next gap at one row.
    pub(super) source_gap_fixed: bool,
    /// Column and starting row of each open block quote bar, outermost first.
    /// Empty unless [`MarkdownOptions::quote_bar`] is set.
    pub(super) quote_bars: Vec<QuoteBar>,
    /// Row the quote bars were last drawn on, so each row gets them once.
    pub(super) quote_bar_row: Option<u32>,
    /// Number given to each footnote label in this render. The key compares
    /// labels with Unicode case folding, as the parser matches them. Empty
    /// unless [`MarkdownOptions::footnotes`] is set.
    pub(super) footnote_numbers: HashMap<UniCase<String>, FootnoteLabel>,
    /// One entry per open footnote definition, outermost first.
    pub(super) footnotes: Vec<FootnoteFrame>,
    /// Set while an HTML block is open under
    /// [`MarkdownOptions::html_subset`]: `true` once it has drawn anything.
    pub(super) html_block: Option<bool>,
    /// True while a comment that opened on an earlier line of the open HTML
    /// block is still open, under [`MarkdownOptions::html_subset`].
    pub(super) html_comment: bool,
    /// `<br>` tags waiting for more of their block to be drawn, under
    /// [`MarkdownOptions::html_subset`]. They take effect before the next
    /// visible content and are dropped at the end of the block.
    pub(super) html_breaks: u32,
    /// True after a `<details>` or `<summary>` tag ended the row, until more
    /// content is drawn, under [`MarkdownOptions::html_subset`]. A source
    /// line break here adds no row, since the tag already started one.
    pub(super) html_row_ended: bool,
    /// Number of `<kbd>` tags open in the current block, under
    /// [`MarkdownOptions::html_subset`].
    pub(super) kbd_depth: u32,
    /// The open `<summary>`, under [`MarkdownOptions::html_subset`].
    pub(super) summary: Option<Summary>,
    /// Set during a fitted render: a row drawn past the bottom of the
    /// buffer is added to it instead of being dropped.
    pub(super) grow: Option<Grow>,
    /// First row painted by the currently open top-level block, if any.
    pub(super) block_start_y: Option<u32>,
    /// True when the currently open top-level block drew an open code fence
    /// without token colors (`plain_open_fence`), so it must not settle early.
    pub(super) drew_plain_open_fence: bool,
    /// True while parsing an isolated tail slice `&markdown[from_byte..]` whose
    /// byte 0 starts immediately after a newline in the full document.
    pub(super) tail_isolated_mode: bool,
}

/// An open block quote bar: its column and the row it opened on, so an empty
/// blockquote (`>`) still draws at least one bar row (upstream PR #2210).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct QuoteBar {
    pub(super) column: u32,
    pub(super) start_y: u32,
}

/// How a fitted render adds rows to its buffer.
#[derive(Clone, Copy, Debug)]
pub(super) struct Grow {
    /// Background of each added cell.
    pub(super) background: Rgba,
    /// Rows the buffer may reach; a row at or past this one is dropped.
    pub(super) max_rows: u32,
}
