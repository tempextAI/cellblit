use super::{
    CodeBlockKind, CodeRenderable, Event, MarkdownMath, MarkdownOptions, MarkdownRenderable,
    MarkdownStyle, MarkdownToken, MarkdownTokenKind, Options, Parser, Range, Renderable,
    RenderableOptions, Tag, TaskMarkers,
};

/// Return the byte offset up to which `content` is settled by the single-pass
/// line scanner, without constructing a [`MarkdownRenderable`].
///
/// Follows the exact rules and accepted CommonMark limits documented on
/// [`MarkdownRenderable::stable_block_boundary`]. In particular, a blank line
/// inside an open list (for example `"- a\n- b\n\n"`) settles at the end of the
/// blank line even though a later matching list item (such as `"- c\n"`) can
/// continue that list as a loose list, causing
/// [`MarkdownRenderer::render_from`](crate::markdown::MarkdownRenderer::render_from)
/// to round the offset back to the list's start. Indented code blocks,
/// CommonMark type 1–5 HTML blocks, and indented list continuations share the
/// same blank-line scanner limit.
#[must_use]
pub fn markdown_stable_boundary(content: &str) -> usize {
    stable_boundary(content)
}

/// Scans `content` line by line and returns the byte offset up to which the
/// CommonMark parse is settled. See
/// [`MarkdownRenderable::stable_block_boundary`] for the rules this follows.
///
/// A line scanner rather than a re-parse: the boundary question is about
/// block *closure* (blank lines, fence markers), which a single pass over
/// lines answers directly, without pulling in `pulldown-cmark` a second
/// time.
pub fn stable_boundary(content: &str) -> usize {
    stable_boundary_with_lock(content).0
}

/// Like [`stable_boundary`], also returning `true` when the scan stopped early
/// on an out-of-scope fence inside an open container (which permanently locks
/// the boundary against advancing on later appends).
pub fn stable_boundary_with_lock(content: &str) -> (usize, bool) {
    let mut pos = 0usize;
    let mut stable = 0usize;
    let mut fence: Option<(char, usize)> = None;
    let mut in_container = false;

    for raw_line in content.split_inclusive('\n') {
        // Strip a trailing LF, then a trailing CR, so a CRLF document reads
        // the same line content a bare-LF document would; `line_end` still
        // counts the full raw line (CR and LF included) so byte accounting
        // stays exact.
        let mut line = raw_line;
        if let Some(stripped) = line.strip_suffix('\n') {
            line = stripped;
        }
        if let Some(stripped) = line.strip_suffix('\r') {
            line = stripped;
        }
        let line_end = pos + raw_line.len();

        if let Some((fence_ch, fence_len)) = fence {
            if is_closing_fence(line, fence_ch, fence_len) {
                fence = None;
                stable = line_end;
            }
            pos = line_end;
            continue;
        }

        if is_blank_line(line) {
            stable = line_end;
            in_container = false;
            pos = line_end;
            continue;
        }

        if let Some(marker) = parse_fence_open(line) {
            if in_container {
                // A fence marker inside an open blockquote or list is out of
                // scope: this scanner does not track container nesting, so
                // it stops here rather than guess. `stable` already holds
                // whatever was legitimately closed before the container
                // opened — the container's own lines were never validated
                // as closed, so they were never folded into `stable`, and
                // returning it now (not the container's start position)
                // is what keeps an unclosed paragraph immediately before
                // the container from being wrongly counted as covered.
                //
                // This is also permanent for this scan: because the
                // function always rescans from byte 0, a later call over
                // longer content hits this same line before it reaches
                // anything after it, and stops here again — even a fence
                // that later closes cleanly, or a blank line that would
                // ordinarily settle everything, does not move the boundary
                // forward again. Recovering past it would need real
                // container tracking, which stays out of scope.
                return (stable, true);
            }
            fence = Some(marker);
            pos = line_end;
            continue;
        }

        if is_container_start(line) {
            in_container = true;
            pos = line_end;
            continue;
        }

        // An ordinary content line keeps the current block open — it might
        // still be a setext underline or a lazy continuation for whatever
        // follows, so it cannot advance `stable` on its own.
        pos = line_end;
    }

    (stable, false)
}

/// The count of leading ASCII space characters, capped by the caller's own
/// checks — CommonMark's "up to 3 spaces of indentation" rule for fence and
/// container markers. Only spaces count; a leading tab falls through to the
/// conservative "not recognized" path in the caller.
pub fn leading_spaces(line: &str) -> usize {
    line.chars().take_while(|&c| c == ' ').count()
}

/// Whether `line` contains only CommonMark blank-line whitespace (ASCII space
/// or tab). Non-ASCII whitespace such as NBSP (`U+00A0`) or em-space (`U+2003`)
/// is ordinary text under CommonMark and does not form a blank line.
pub fn is_blank_line(line: &str) -> bool {
    line.bytes().all(|b| b == b' ' || b == b'\t')
}

/// Parses a fence-opening line: `` ` `` or `~` repeated 3 or more times,
/// indented at most 3 spaces. A backtick fence is rejected if a backtick
/// appears later on the line — that disqualifies it as an opener under
/// CommonMark, and treating the line as ordinary text is exactly correct in
/// that case, not merely a safe fallback.
pub fn parse_fence_open(line: &str) -> Option<(char, usize)> {
    let indent = leading_spaces(line);
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let first = rest.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let mut len = 0usize;
    let mut consumed = 0usize;
    for c in rest.chars() {
        if c == first {
            len += 1;
            consumed += c.len_utf8();
        } else {
            break;
        }
    }
    if len < 3 {
        return None;
    }
    let info = &rest[consumed..];
    if first == '`' && info.contains('`') {
        return None;
    }
    Some((first, len))
}

/// Whether `block`, the source of one code block, opens a fence that its
/// last line does not close.
///
/// Block-quote markers and indentation before a line are ignored, so a
/// fence inside a quote is read the same way. A misread can only report a
/// fence as closed, which leaves it highlighted.
pub fn fence_is_open(block: &str) -> bool {
    fn unprefixed(line: &str) -> &str {
        line.trim_start_matches([' ', '\t', '>'])
    }
    let mut lines = block.lines();
    let Some((open_ch, open_len)) = lines.next().map(unprefixed).and_then(parse_fence_open) else {
        return false;
    };
    lines
        .last()
        .is_none_or(|last| !is_closing_fence(unprefixed(last), open_ch, open_len))
}

/// Whether `line` closes a fence opened with `open_ch` repeated `open_len`
/// times: the same character, at least as many repeats, indented at most 3
/// spaces, with nothing but whitespace after the marker.
pub fn is_closing_fence(line: &str, open_ch: char, open_len: usize) -> bool {
    let indent = leading_spaces(line);
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    let mut len = 0usize;
    let mut consumed = 0usize;
    for c in rest.chars() {
        if c == open_ch {
            len += 1;
            consumed += c.len_utf8();
        } else {
            break;
        }
    }
    if len < open_len {
        return false;
    }
    rest[consumed..].chars().all(|c| c == ' ' || c == '\t')
}

/// Whether `line` opens a blockquote (`>`) or a list item (`-`, `+`, `*`, or
/// a digit run followed by `.` or `)`, each followed by whitespace or end of
/// line), indented at most 3 spaces. Used only to decide when a fence marker
/// is inside a container and out of scope; list and blockquote content
/// itself is not otherwise tracked.
///
/// Deliberately imprecise in one direction: a thematic break like `* * *`
/// also matches the list-item shape (`*` followed by a space) and is
/// misread as a container start. Left as is — `stable` only ever advances
/// past a line that closed via the blank-line or fence-close rule, so a
/// false container reading cannot make anything look more settled than it
/// is; the only cost is an unnecessary early stop if a fence marker happens
/// to follow, which is the conservative direction this scanner is meant to
/// err in.
pub fn is_container_start(line: &str) -> bool {
    let indent = leading_spaces(line);
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    if rest.starts_with('>') {
        return true;
    }
    let Some(first) = rest.chars().next() else {
        return false;
    };
    if first == '-' || first == '+' || first == '*' {
        let after = &rest[first.len_utf8()..];
        return after.is_empty() || after.starts_with(' ');
    }
    if first.is_ascii_digit() {
        let mut consumed = 0usize;
        for c in rest.chars() {
            if c.is_ascii_digit() {
                consumed += c.len_utf8();
            } else {
                break;
            }
        }
        let after_digits = &rest[consumed..];
        if let Some(marker) = after_digits.chars().next() {
            if marker == '.' || marker == ')' {
                let after_marker = &after_digits[marker.len_utf8()..];
                return after_marker.is_empty() || after_marker.starts_with(' ');
            }
        }
    }
    false
}

pub fn nonnegative_margin(margin: i32) -> u32 {
    u32::try_from(margin).unwrap_or(0)
}

pub fn i32_from_u32(value: u32) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

pub fn parser_options(math: bool) -> Options {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_TASKLISTS);
    if math {
        options.insert(Options::ENABLE_MATH);
    }
    options
}

/// Split `content`, whose top-level blocks are `tokens`, into the blocks a
/// render-node hook is offered.
///
/// A scoped hook (code blocks only, display math only, or a chain of such
/// hooks) gets ordinary blocks merged into runs, so only the blocks it can
/// replace stand alone.
pub fn markdown_blocks(
    content: &str,
    tokens: Vec<MarkdownToken>,
    scoped: bool,
) -> Vec<MarkdownToken> {
    if !scoped {
        return tokens;
    }

    let mut coalesced = Vec::new();
    let mut ordinary: Option<Range<usize>> = None;
    for token in tokens {
        if matches!(
            token.kind,
            MarkdownTokenKind::Code
                | MarkdownTokenKind::Table
                | MarkdownTokenKind::BlockQuote
                | MarkdownTokenKind::HorizontalRule
                | MarkdownTokenKind::Math
        ) {
            flush_ordinary(content, &mut ordinary, &mut coalesced);
            coalesced.push(token);
        } else if let Some(range) = ordinary.as_mut() {
            range.end = token.source.end;
        } else {
            ordinary = Some(token.source);
        }
    }
    flush_ordinary(content, &mut ordinary, &mut coalesced);
    coalesced
}

pub fn flush_ordinary(
    content: &str,
    ordinary: &mut Option<Range<usize>>,
    tokens: &mut Vec<MarkdownToken>,
) {
    let Some(range) = ordinary.take() else {
        return;
    };
    let raw = content.get(range.clone()).unwrap_or_default().to_owned();
    if raw.is_empty() {
        return;
    }
    tokens.push(MarkdownToken {
        kind: MarkdownTokenKind::Paragraph,
        raw,
        lang: None,
        text: String::new(),
        math: Vec::new(),
        source: range,
    });
}

/// A top-level block that has started and not yet ended.
pub struct OpenBlock {
    kind: MarkdownTokenKind,
    source: Range<usize>,
    lang: Option<String>,
    code: String,
    pub math: Vec<MarkdownMath>,
    /// Events seen between the block's start and its end.
    content_events: usize,
}

pub fn top_level_tokens(content: &str, math: bool) -> Vec<MarkdownToken> {
    let mut tokens = Vec::new();
    let mut open: Option<OpenBlock> = None;

    for (event, range) in Parser::new_ext(content, parser_options(math)).into_offset_iter() {
        let closes_top_level = matches!(event, Event::End(_))
            && open.as_ref().is_some_and(|block| block.source == range);
        if !closes_top_level && let Some(block) = open.as_mut() {
            block.content_events += 1;
        }
        match event {
            Event::Start(tag) if open.is_none() => {
                let (kind, lang) = token_start(&tag);
                open = Some(OpenBlock {
                    kind,
                    source: range,
                    lang,
                    code: String::new(),
                    math: Vec::new(),
                    content_events: 0,
                });
            }
            Event::Text(text) => {
                if let Some(block) = open.as_mut()
                    && block.kind == MarkdownTokenKind::Code
                {
                    block.code.push_str(&text);
                }
            }
            Event::InlineMath(source) => {
                if let Some(block) = open.as_mut() {
                    block.math.push(MarkdownMath {
                        display: false,
                        source: source.to_string(),
                    });
                }
            }
            Event::DisplayMath(source) => {
                if let Some(block) = open.as_mut() {
                    // `$$` on lines of their own leaves line breaks around
                    // the source; they are layout, not math.
                    block.math.push(MarkdownMath {
                        display: true,
                        source: source.trim_matches(['\n', '\r']).to_owned(),
                    });
                }
            }
            Event::End(_) => {
                if closes_top_level && let Some(block) = open.take() {
                    tokens.push(close_block(content, block));
                }
            }
            Event::Rule if open.is_none() => tokens.push(build_token(
                content,
                MarkdownTokenKind::HorizontalRule,
                range,
                None,
                String::new(),
            )),
            Event::Html(_) if open.is_none() => tokens.push(build_token(
                content,
                MarkdownTokenKind::Html,
                range,
                None,
                String::new(),
            )),
            _ => {}
        }
    }
    tokens
}

/// Build the token for a block that just ended.
///
/// A paragraph whose only content is one display-math span becomes a
/// [`MarkdownTokenKind::Math`] token whose `text` is the math source.
pub fn close_block(content: &str, block: OpenBlock) -> MarkdownToken {
    let OpenBlock {
        kind,
        source,
        lang,
        code,
        math,
        content_events,
    } = block;
    let display_only = kind == MarkdownTokenKind::Paragraph
        && content_events == 1
        && math.len() == 1
        && math.first().is_some_and(|span| span.display);
    let mut token = if display_only {
        let text = math.first().map_or_default(|span| span.source.clone());
        let mut token = build_token(
            content,
            MarkdownTokenKind::Math,
            source,
            lang,
            String::new(),
        );
        token.text = text;
        token
    } else {
        build_token(content, kind, source, lang, code)
    };
    token.math = math;
    token
}

pub fn token_start(tag: &Tag<'_>) -> (MarkdownTokenKind, Option<String>) {
    match tag {
        Tag::Paragraph => (MarkdownTokenKind::Paragraph, None),
        Tag::Heading { .. } => (MarkdownTokenKind::Heading, None),
        Tag::BlockQuote(_) => (MarkdownTokenKind::BlockQuote, None),
        Tag::CodeBlock(kind) => (
            MarkdownTokenKind::Code,
            match kind {
                CodeBlockKind::Fenced(info) => Some(info.to_string()),
                CodeBlockKind::Indented => None,
            },
        ),
        Tag::List(_) => (MarkdownTokenKind::List, None),
        Tag::Table(_) => (MarkdownTokenKind::Table, None),
        Tag::HtmlBlock => (MarkdownTokenKind::Html, None),
        _ => (MarkdownTokenKind::Other, None),
    }
}

pub fn build_token(
    content: &str,
    kind: MarkdownTokenKind,
    source: Range<usize>,
    lang: Option<String>,
    code: String,
) -> MarkdownToken {
    MarkdownToken {
        kind,
        raw: content.get(source.clone()).unwrap_or_default().to_owned(),
        lang,
        text: if kind == MarkdownTokenKind::Code {
            code.strip_suffix('\n').unwrap_or(&code).to_owned()
        } else {
            String::new()
        },
        math: Vec::new(),
        source,
    }
}

/// How a default block child is built: the renderable's flags, and whether a
/// hosted code block draws its line numbers.
#[derive(Clone)]
pub struct DefaultChildFlags {
    pub streaming: bool,
    pub conceal: bool,
    pub math: bool,
    pub line_numbers: bool,
    /// The block ends the text and the open-fence setting is on.
    pub plain_open_fence: bool,
    /// Custom concealed task-list markers to inherit.
    pub task_markers: Option<TaskMarkers>,
    /// Inline span hook to inherit on nested markdown children (never code blocks).
    pub inline_hook: Option<crate::markdown::MarkdownInlineHook>,
    /// Inline hook filter to inherit on nested markdown children.
    pub inline_hook_filter: Option<Vec<String>>,
    /// Shared parent inline-hook cache and scope id (`index + 1`) for hosted prose blocks.
    pub inline_hook_cache: Option<(
        std::rc::Rc<std::cell::RefCell<crate::markdown::renderer::InlineHookCache>>,
        usize,
    )>,
}

pub fn default_renderable(
    id: &str,
    token: &MarkdownToken,
    style: &MarkdownStyle,
    flags: DefaultChildFlags,
    width: u32,
) -> Box<dyn Renderable> {
    let DefaultChildFlags {
        streaming,
        conceal,
        math,
        line_numbers,
        plain_open_fence,
        task_markers,
        inline_hook,
        inline_hook_filter,
        inline_hook_cache,
    } = flags;
    if token.kind == MarkdownTokenKind::Code {
        // An open fence is built without a language, so it is drawn plain.
        let lang = if plain_open_fence && fence_is_open(&token.raw) {
            None
        } else {
            token.lang.as_deref()
        };
        let mut renderable = CodeRenderable::from_content(
            id,
            token.text.clone(),
            lang,
            RenderableOptions::default(),
        );
        renderable.set_theme(style.code_theme.clone());
        {
            use crate::retained::TextBufferRenderable as _;
            if let Some(fg) = style.code_block.fg {
                renderable.set_fg(fg);
            }
            if let Some(bg) = style.code_block.bg {
                renderable.set_bg(bg);
            }
            renderable.set_attributes(style.code_block.attributes);
        }
        renderable.set_streaming(streaming);
        renderable.set_conceal(conceal);
        renderable.set_show_line_numbers(line_numbers);
        renderable.state.width = Some(width);
        renderable.state.height = Some(renderable.measure(width));
        Box::new(renderable)
    } else {
        let mut renderable = MarkdownRenderable::new(
            id,
            MarkdownOptions {
                content: token.raw.clone(),
                style: style.clone(),
                streaming,
                conceal,
                layout: crate::markdown::MarkdownOptions {
                    math,
                    ..crate::markdown::MarkdownOptions::default()
                },
                ..MarkdownOptions::default()
            },
        );
        renderable.set_plain_open_fence(plain_open_fence);
        renderable.set_task_markers(task_markers);
        renderable.set_inline_hook(inline_hook);
        renderable.set_inline_hook_filter(inline_hook_filter);
        if let Some((cache, scope_id)) = inline_hook_cache {
            renderable.share_inline_hook_cache(cache, scope_id);
        }
        renderable.state.width = Some(width);
        renderable.state.height = Some(renderable.measure(width));
        Box::new(renderable)
    }
}
