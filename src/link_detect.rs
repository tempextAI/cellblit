//! Link detection in text, after `lib/detect-links.ts` of `anomalyco/opentui`.
//!
//! Offsets are byte offsets into the content and always fall on char
//! boundaries. Upstream counts UTF-16 code units, so the numbers differ once
//! the text before a link holds a character outside ASCII.
//!
//! File references (`PATH[:LINE[:COL]]`) are not in upstream; only
//! [`detect_links_with_policy`] finds them, when its policy has a file link
//! base.

use std::fmt::Write as _;
use std::ops::Range;
use std::path::Path;

use crate::highlight::{MergedStyle, SyntaxStyleRegistry};
use crate::link::LinkPolicy;
use crate::text::{TextChunk, TextChunkLink};

/// One detected link: a byte range of the content and the URL it points to.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkRange {
    /// Byte offset of the first byte of the range.
    pub start: usize,
    /// Byte offset one past the last byte of the range.
    pub end: usize,
    /// URL the range links to.
    pub url: String,
    /// Whether the range is the label of a Markdown link rather than its URL.
    pub is_label: bool,
    /// Whether the range is a bare URL, one found in the text with no
    /// Markdown or highlight around it.
    pub is_bare: bool,
}

/// One syntax highlight over the content, as a highlighter reports it.
///
/// Stands in for upstream's tree-sitter `SimpleHighlight` tuple. Only the
/// `conceal` value an empty replacement gives is read, so it is one flag.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkHighlight {
    /// Byte offset of the first highlighted byte.
    pub start: usize,
    /// Byte offset one past the last highlighted byte.
    pub end: usize,
    /// Highlight group, such as `markup.link.url` or `conceal`.
    pub group: String,
    /// Whether the highlight conceals its text with an empty replacement.
    pub conceal_empty: bool,
}

impl LinkHighlight {
    /// Highlight of `group` over the bytes `start..end`, not concealed.
    #[must_use]
    pub fn new(start: usize, end: usize, group: impl Into<String>) -> Self {
        Self {
            start,
            end,
            group: group.into(),
            conceal_empty: false,
        }
    }

    /// Set whether the highlight conceals its text with an empty replacement.
    #[must_use]
    pub const fn with_conceal_empty(mut self, conceal_empty: bool) -> Self {
        self.conceal_empty = conceal_empty;
        self
    }
}

/// Highlight groups whose text is a link target.
const URL_SCOPES: [&str; 2] = ["markup.link.url", "string.special.url"];

/// Remove the backslash of each Markdown escape in a link destination.
///
/// A backslash before an ASCII punctuation character is dropped and the
/// character kept; any other backslash stays, so `a\_b\q` becomes `a_b\q`.
#[must_use]
pub fn normalize_markdown_link_target(destination: &str) -> String {
    let mut normalized = String::with_capacity(destination.len());
    let mut characters = destination.chars().peekable();
    // Each pass takes one or two characters, so it ends with the input.
    while let Some(character) = characters.next() {
        if character == '\\'
            && let Some(escaped) = characters.next_if(char::is_ascii_punctuation)
        {
            normalized.push(escaped);
            continue;
        }
        normalized.push(character);
    }
    normalized
}

/// Trailing characters cut from a bare URL whatever comes before them.
const TRAILING_PUNCTUATION: &[u8] = b".,!?;:]}'";

/// Find the links in `content`: highlighted URLs, the Markdown labels before
/// them, and bare `http://` and `https://` URLs.
///
/// A highlight of group `markup.link.url` or `string.special.url` gives a
/// range over its text, whatever the scheme. When that text follows `](`, with
/// an optional `<` and whitespace between, the `markup.link.label` highlight
/// that ends at the `]` gives a label range, and both ranges carry the URL
/// with its Markdown escapes removed.
///
/// A bare URL starts at `http://` or `https://` in any case, runs to the next
/// whitespace, `<`, `>`, `"` or backtick, and needs one character after the
/// `//`. Trailing `. , ! ? ; : ] } '` are cut, a trailing `)` while the URL
/// holds more `)` than `(`, and a trailing run of `*`, `_` or `~` that a
/// `conceal` highlight with an empty replacement covers. A bare URL that
/// overlaps a `markup.raw` or `markup.raw.*` highlight, or a highlighted URL
/// or label range, is dropped.
///
/// Ranges come back sorted by start ascending, end descending, label first.
/// A URL or conceal highlight whose range is not a char range of `content`
/// is skipped.
#[must_use]
pub fn detect_link_ranges(content: &str, highlights: &[LinkHighlight]) -> Vec<LinkRange> {
    let mut ranges = Vec::new();
    let mut raw_ranges = Vec::new();
    // `(end, start)` pairs, searched by end.
    let mut labels = Vec::new();
    let mut concealed = Vec::new();
    for highlight in highlights {
        let (start, end) = (highlight.start, highlight.end);
        let group = highlight.group.as_str();
        if group == "conceal" && highlight.conceal_empty && is_delimiter_run(content, start, end) {
            concealed.push((end, start));
        }
        if group == "markup.raw" || group.starts_with("markup.raw.") {
            raw_ranges.push((start, end));
        }
        if group == "markup.link.label" {
            labels.push((end, start));
        }
        if !URL_SCOPES.contains(&group) {
            continue;
        }
        if let Some(url) = content.get(start..end).filter(|url| !url.is_empty()) {
            ranges.push(LinkRange {
                start,
                end,
                url: url.to_owned(),
                is_label: false,
                is_bare: false,
            });
        }
    }
    // Upstream's maps keep the last delimiter and the lowest label start for
    // an end; the stable sort leaves that delimiter last among equal ends.
    concealed.sort_by_key(|&(end, _)| end);
    labels.sort_unstable();

    let mut label_ranges = Vec::new();
    for range in &mut ranges {
        let Some((start, end)) = markdown_label(content, range.start, &labels) else {
            continue;
        };
        range.url = normalize_markdown_link_target(&range.url);
        label_ranges.push(LinkRange {
            start,
            end,
            url: range.url.clone(),
            is_label: true,
            is_bare: false,
        });
    }
    ranges.extend(label_ranges);

    push_bare_urls(content, &mut raw_ranges, &concealed, &mut ranges);
    sort_ranges(&mut ranges);
    ranges
}

/// Sort `ranges` by start ascending, end descending, label first.
fn sort_ranges(ranges: &mut [LinkRange]) {
    ranges.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then(b.end.cmp(&a.end))
            .then(b.is_label.cmp(&a.is_label))
    });
}

/// Whether `content[start..end]` is a non-empty run of `*`, `_` and `~`.
fn is_delimiter_run(content: &str, start: usize, end: usize) -> bool {
    content.get(start..end).is_some_and(|text| {
        !text.is_empty() && text.bytes().all(|byte| matches!(byte, b'*' | b'_' | b'~'))
    })
}

/// The label `(start, end)` that ends at the `]` of a `](` before the URL
/// that starts at byte `url_start`, with an optional `<` and whitespace
/// between. `labels` holds `(end, start)` pairs sorted ascending.
fn markdown_label(
    content: &str,
    url_start: usize,
    labels: &[(usize, usize)],
) -> Option<(usize, usize)> {
    let before = content.get(..url_start)?;
    let before = before.strip_suffix('<').unwrap_or(before);
    let bracket = before
        .trim_end_matches(is_js_whitespace)
        .strip_suffix("](")?
        .len();
    let index = labels.partition_point(|&(end, _)| end < bracket);
    let &(end, start) = labels.get(index).filter(|&&(end, _)| end == bracket)?;
    Some((start, end))
}

/// Start of the concealed delimiter that ends at byte `end`, if one does.
/// `concealed` holds `(end, start)` pairs sorted by end; the last pair for an
/// end wins, as upstream's map keeps the last one set.
fn concealed_start(concealed: &[(usize, usize)], end: usize) -> Option<usize> {
    let index = concealed.partition_point(|&(delimiter_end, _)| delimiter_end <= end);
    let &(delimiter_end, start) = concealed.get(index.checked_sub(1)?)?;
    (delimiter_end == end).then_some(start)
}

/// Append to `ranges` the bare URLs of `content` that overlap no raw range
/// and no range already in `ranges`.
fn push_bare_urls(
    content: &str,
    raw_ranges: &mut [(usize, usize)],
    concealed: &[(usize, usize)],
    ranges: &mut Vec<LinkRange>,
) {
    raw_ranges.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    ranges.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
    let (mut raw_index, mut range_index) = (0, 0);
    let mut position = 0;
    // Each pass moves `position` forward by one byte or past a whole match,
    // and the two cursors only move forward.
    while position < content.len() {
        let Some(match_end) = bare_url_match_end(content, position) else {
            position += 1;
            continue;
        };
        let start = position;
        position = match_end;
        let end = trimmed_url_end(content.as_bytes(), start, match_end, concealed);
        if end == start {
            continue;
        }
        while raw_ranges
            .get(raw_index)
            .is_some_and(|&(_, raw_end)| raw_end <= start)
        {
            raw_index += 1;
        }
        if raw_ranges
            .get(raw_index)
            .is_some_and(|&(raw_start, _)| raw_start < end)
        {
            continue;
        }
        while ranges
            .get(range_index)
            .is_some_and(|range| range.end <= start)
        {
            range_index += 1;
        }
        if ranges
            .get(range_index)
            .is_some_and(|range| range.start < end)
        {
            continue;
        }
        ranges.push(LinkRange {
            start,
            end,
            url: content[start..end].to_owned(),
            is_label: false,
            is_bare: true,
        });
    }
}

/// End of the bare URL match `bytes[start..match_end]` after concealed
/// delimiters, trailing punctuation and unbalanced `)` are cut.
fn trimmed_url_end(
    bytes: &[u8],
    start: usize,
    match_end: usize,
    concealed: &[(usize, usize)],
) -> usize {
    let (open_parens, mut close_parens) = bytes
        .get(start..match_end)
        .unwrap_or_default()
        .iter()
        .fold((0_usize, 0_usize), |(open, close), &byte| match byte {
            b'(' => (open + 1, close),
            b')' => (open, close + 1),
            _ => (open, close),
        });
    let mut end = match_end;
    // Each pass cuts at least one byte or stops, so it runs at most
    // `match_end - start` times.
    while end > start {
        if let Some(delimiter_start) =
            concealed_start(concealed, end).filter(|&delimiter_start| delimiter_start >= start)
        {
            debug_assert!(delimiter_start < end, "a delimiter run is never empty");
            end = delimiter_start;
            continue;
        }
        let Some(&last) = bytes.get(end - 1) else {
            break;
        };
        if last == b')' && close_parens > open_parens {
            close_parens -= 1;
        } else if !TRAILING_PUNCTUATION.contains(&last) {
            break;
        }
        end -= 1;
    }
    end
}

/// End of the bare URL match that starts at byte `start`, if one does.
fn bare_url_match_end(content: &str, start: usize) -> Option<usize> {
    let body_start = start + scheme_prefix_len(&content.as_bytes()[start..])?;
    let body = content.get(body_start..)?;
    let body_len = body.find(is_url_stop).unwrap_or(body.len());
    (body_len > 0).then_some(body_start + body_len)
}

/// Length of an `http://` or `https://` prefix of `bytes`, in any case.
fn scheme_prefix_len(bytes: &[u8]) -> Option<usize> {
    if !bytes.get(..4)?.eq_ignore_ascii_case(b"http") {
        return None;
    }
    let scheme_len = if bytes
        .get(4)
        .is_some_and(|byte| byte.eq_ignore_ascii_case(&b's'))
    {
        5
    } else {
        4
    };
    (bytes.get(scheme_len..scheme_len + 3)? == b"://").then_some(scheme_len + 3)
}

/// Whether `character` ends a bare URL: JavaScript `\s`, `<`, `>`, `"` or a
/// backtick.
fn is_url_stop(character: char) -> bool {
    matches!(character, '<' | '>' | '"' | '`') || is_js_whitespace(character)
}

/// JavaScript `\s`: Unicode `White_Space` without U+0085, plus U+FEFF.
fn is_js_whitespace(character: char) -> bool {
    (character.is_whitespace() && character != '\u{85}') || character == '\u{feff}'
}

/// Split `chunks` at the edges of the links that [`detect_link_ranges`] finds
/// in `content`, and link each part a range covers.
///
/// Each part keeps the style of its chunk. A chunk with empty text or a link
/// is passed through. A chunk sits at `source_ranges[i]` when that is given,
/// else at the first place its text occurs in `content` after the end of the
/// chunk before it; a chunk not found is passed through. A chunk whose text is
/// not the content at its place is not split, and is linked whole only when
/// the next range is a label that starts before the chunk end. A range that is
/// not a char range of `content` links nothing.
#[must_use]
pub fn detect_links(
    chunks: Vec<TextChunk>,
    content: &str,
    highlights: &[LinkHighlight],
    source_ranges: Option<&[Range<usize>]>,
) -> Vec<TextChunk> {
    let ranges = detect_link_ranges(content, highlights);
    link_chunks(chunks, content, ranges, source_ranges, None)
}

/// [`detect_links`] that also gives each part a bare URL covers the
/// `markup.link.label` style of `styles`.
///
/// Only bare URLs are restyled, not links that a highlight or a Markdown
/// label marks. The label style's foreground and background replace those of
/// the part when it sets them, and its attributes are added to the part's
/// own. A registry with no `markup.link.label` style changes nothing, as
/// [`detect_links`] does.
#[must_use]
pub fn detect_links_with_syntax_style(
    chunks: Vec<TextChunk>,
    content: &str,
    highlights: &[LinkHighlight],
    source_ranges: Option<&[Range<usize>]>,
    styles: &SyntaxStyleRegistry,
) -> Vec<TextChunk> {
    let ranges = detect_link_ranges(content, highlights);
    let label_style = styles.merge_styles(&["markup.link.label"]);
    link_chunks(chunks, content, ranges, source_ranges, Some(&label_style))
}

/// [`detect_links`] after dropping each range whose URL `policy` does not
/// allow or whose URL is longer than `max_url_bytes` bytes.
///
/// A Markdown label carries the URL of its link, so it is dropped with it.
/// Ranges are dropped before any chunk is split, so a rejected URL splits
/// nothing, and a disabled policy links nothing.
///
/// When `policy` has a file link base
/// ([`LinkPolicy::set_file_link_base`]), file references are linked too:
///
/// 1. A path is a run of ASCII letters and digits, `_ - . / + @ ~ %`, and
///    alphanumeric characters outside ASCII. Any other character ends it.
/// 2. A path starts at the start of the content or after a character that is
///    neither a path character nor `:`, so none starts inside `https://...`.
/// 3. Trailing `.` characters are cut from the path.
/// 4. A `:` and 1 to 9 digits with a value of at least 1 right after the path
///    is the line; a second such group is the column. Nothing else after the
///    path is part of the link.
/// 5. The path has an extension when its last segment ends in `.` and 1 to
///    10 ASCII letters or digits, the first a letter, with at least one
///    character before that `.`.
/// 6. With a line, a path counts when it has a `/` or an extension; without
///    one, it needs both. So `src/app.rs` counts, and `README.md`,
///    `self.cells`, `and/or` and `/help` do not.
/// 7. A path that starts with `~` is not linked.
/// 8. A path that overlaps a URL or label range is dropped. A `markup.raw`
///    highlight does not drop it, unlike a bare URL.
/// 9. Windows drive letters and `\` separators are not supported.
///
/// The target is `file://`, the absolute path, then `#LINE` or `#LINE:COL`
/// when a position is written. A relative path is joined to the base with one
/// `/`, as text: no file is checked and `.` and `..` are kept. Each byte other
/// than an ASCII letter, a digit or one of `-._~/` is percent-encoded. The
/// target then passes the same scheme and length checks as a URL.
#[must_use]
pub fn detect_links_with_policy(
    chunks: Vec<TextChunk>,
    content: &str,
    highlights: &[LinkHighlight],
    source_ranges: Option<&[Range<usize>]>,
    policy: &LinkPolicy,
    max_url_bytes: usize,
) -> Vec<TextChunk> {
    let mut ranges = detect_link_ranges(content, highlights);
    if let Some(base) = policy.file_link_base() {
        let mut paths = file_reference_ranges(content, base);
        paths.retain(|path| {
            !ranges
                .iter()
                .any(|range| range.start < path.end && path.start < range.end)
        });
        ranges.extend(paths);
        sort_ranges(&mut ranges);
    }
    ranges.retain(|range| range.url.len() <= max_url_bytes && policy.allows(&range.url));
    link_chunks(chunks, content, ranges, source_ranges, None)
}

/// Whether `character` may be part of a file reference path.
fn is_path_char(character: char) -> bool {
    if character.is_ascii() {
        character.is_ascii_alphanumeric()
            || matches!(character, '_' | '-' | '.' | '/' | '+' | '@' | '~' | '%')
    } else {
        character.is_alphanumeric()
    }
}

/// The file references of `content`, as [`detect_links_with_policy`]
/// describes them, before any overlap with a URL range is checked.
fn file_reference_ranges(content: &str, base: &Path) -> Vec<LinkRange> {
    let mut ranges = Vec::new();
    let mut position = 0;
    // Each pass moves `position` past a run of at least one path character.
    while let Some(offset) = content[position..].find(is_path_char) {
        let start = position + offset;
        let run_end = content[start..]
            .find(|character| !is_path_char(character))
            .map_or(content.len(), |length| start + length);
        position = run_end;
        if content[..start].ends_with(':') {
            continue;
        }
        if let Some(range) = file_reference(content, start, run_end, base) {
            ranges.push(range);
        }
    }
    ranges
}

/// The link for the path at the start of the run of path characters
/// `content[start..run_end]`, if it is a file reference.
fn file_reference(content: &str, start: usize, run_end: usize, base: &Path) -> Option<LinkRange> {
    let path = content[start..run_end].trim_end_matches('.');
    if path.is_empty() || path.starts_with('~') {
        return None;
    }
    let path_end = start + path.len();
    let line = position_number(content, path_end);
    let column = line.and_then(|(_, line_end)| position_number(content, line_end));
    let has_slash = path.contains('/');
    let counts = if line.is_some() {
        has_slash || has_extension(path)
    } else {
        has_slash && has_extension(path)
    };
    if !counts {
        return None;
    }
    let mut url = String::from("file://");
    if !path.starts_with('/') {
        let base = base.as_os_str().as_encoded_bytes();
        let base_len = base
            .iter()
            .rposition(|&byte| byte != b'/')
            .map_or(0, |last| last + 1);
        push_percent_encoded(&mut url, &base[..base_len]);
        url.push('/');
    }
    push_percent_encoded(&mut url, path.as_bytes());
    let end = match (line, column) {
        (Some((line, _)), Some((column, column_end))) => {
            let _ = write!(url, "#{line}:{column}");
            column_end
        }
        (Some((line, line_end)), None) => {
            let _ = write!(url, "#{line}");
            line_end
        }
        (None, _) => path_end,
    };
    Some(LinkRange {
        start,
        end,
        url,
        is_label: false,
        is_bare: false,
    })
}

/// The value of the `:` and 1 to 9 digits at byte `at` of `content`, and the
/// byte after them, when the value is at least 1.
fn position_number(content: &str, at: usize) -> Option<(u32, usize)> {
    let digits = content.get(at..)?.strip_prefix(':')?;
    let length = digits.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=9).contains(&length) {
        return None;
    }
    let value: u32 = digits[..length].parse().ok()?;
    (value >= 1).then_some((value, at + 1 + length))
}

/// Whether the last segment of `path` ends in `.` and 1 to 10 ASCII letters
/// or digits, the first a letter, with at least one character before the `.`.
fn has_extension(path: &str) -> bool {
    let segment = path.rsplit('/').next().unwrap_or(path);
    let Some((stem, extension)) = segment.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty()
        && (1..=10).contains(&extension.len())
        && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        && extension
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic())
}

/// Append `bytes` to `url`, each byte other than an ASCII letter, a digit or
/// one of `-._~/` as `%XX`.
fn push_percent_encoded(url: &mut String, bytes: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            url.push(char::from(byte));
        } else {
            url.push('%');
            url.push(char::from(HEX[usize::from(byte >> 4)]));
            url.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
}

/// Split `chunks` at the edges of `ranges`, which [`detect_link_ranges`]
/// found in `content`, as [`detect_links`] describes. A part a bare range
/// covers takes `bare_style` when it is given.
fn link_chunks(
    chunks: Vec<TextChunk>,
    content: &str,
    mut ranges: Vec<LinkRange>,
    source_ranges: Option<&[Range<usize>]>,
    bare_style: Option<&MergedStyle>,
) -> Vec<TextChunk> {
    // A label highlight's start is not checked, so a label range may split a
    // char or run backwards.
    ranges.retain(|range| content.get(range.start..range.end).is_some());
    if ranges.is_empty() {
        return chunks;
    }
    let mut linked = Vec::with_capacity(chunks.len() + 2 * ranges.len());
    let (mut content_position, mut range_index) = (0, 0);
    for (index, mut chunk) in chunks.into_iter().enumerate() {
        if chunk.text.is_empty() || chunk.link.is_some() {
            linked.push(chunk);
            continue;
        }
        let provided = source_ranges.and_then(|source_ranges| source_ranges.get(index));
        let found = match provided {
            Some(range) => Some(range.clone()),
            None => find_from(content, &chunk.text, content_position)
                .map(|start| start..start + chunk.text.len()),
        };
        let Some(Range { start, end }) = found else {
            linked.push(chunk);
            continue;
        };
        content_position = end;
        while ranges
            .get(range_index)
            .is_some_and(|range| range.end <= start)
        {
            range_index += 1;
        }
        if content.get(start..end) != Some(chunk.text.as_str()) {
            if let Some(range) = ranges
                .get(range_index)
                .filter(|range| range.is_label && range.start < end)
            {
                chunk.link = Some(TextChunkLink {
                    url: range.url.clone(),
                });
            }
            linked.push(chunk);
            continue;
        }
        split_chunk(
            chunk,
            start,
            &ranges,
            &mut range_index,
            bare_style,
            &mut linked,
        );
    }
    linked
}

/// Push the parts of `chunk`, which is the content at `start..start + len`,
/// split at the edges of `ranges` from `range_index` on. The index stays on a
/// range that runs past the chunk end, so the next chunk links its rest.
fn split_chunk(
    mut chunk: TextChunk,
    start: usize,
    ranges: &[LinkRange],
    range_index: &mut usize,
    bare_style: Option<&MergedStyle>,
    linked: &mut Vec<TextChunk>,
) {
    let end = start + chunk.text.len();
    let mut position = start;
    // Each pass moves `range_index` forward or stops, so over all chunks the
    // passes number at most the chunks plus the ranges.
    while let Some(range) = ranges.get(*range_index) {
        if range.end <= position {
            *range_index += 1;
            continue;
        }
        if range.start >= end {
            break;
        }
        let link_start = position.max(range.start);
        let link_end = end.min(range.end);
        let link = Some(TextChunkLink {
            url: range.url.clone(),
        });
        let part_style = bare_style.filter(|_| range.is_bare);
        if link_start == start && link_end == end {
            chunk.link = link;
            if let Some(style) = part_style {
                apply_style(&mut chunk, style);
            }
            linked.push(chunk);
            return;
        }
        if link_start > position {
            linked.push(chunk_part(
                &chunk,
                &chunk.text[position - start..link_start - start],
                None,
            ));
        }
        let mut part = chunk_part(
            &chunk,
            &chunk.text[link_start - start..link_end - start],
            link,
        );
        if let Some(style) = part_style {
            apply_style(&mut part, style);
        }
        linked.push(part);
        position = link_end;
        if position == end {
            break;
        }
        *range_index += 1;
    }
    if position == start {
        linked.push(chunk);
    } else if position < end {
        linked.push(chunk_part(&chunk, &chunk.text[position - start..], None));
    }
}

/// Replace the colours of `chunk` with those `style` sets and add the
/// attributes of `style` to its own.
fn apply_style(chunk: &mut TextChunk, style: &MergedStyle) {
    if style.fg.is_some() {
        chunk.fg = style.fg;
    }
    if style.bg.is_some() {
        chunk.bg = style.bg;
    }
    chunk.attributes = Some(chunk.attributes.unwrap_or_default() | style.attributes);
}

/// A chunk of `text` with the style of `chunk` and `link`.
fn chunk_part(chunk: &TextChunk, text: &str, link: Option<TextChunkLink>) -> TextChunk {
    TextChunk {
        text: text.to_owned(),
        fg: chunk.fg,
        bg: chunk.bg,
        attributes: chunk.attributes,
        link,
    }
}

/// Byte offset of the first `needle` in `content` at or after byte `from`, as
/// JavaScript `indexOf` with a start position.
fn find_from(content: &str, needle: &str, from: usize) -> Option<usize> {
    // A match starts on a char boundary, so the search can start at the next
    // one; the scan passes at most three bytes.
    let from = (from..=content.len()).find(|&position| content.is_char_boundary(position))?;
    content[from..].find(needle).map(|offset| from + offset)
}

#[cfg(test)]
#[path = "link_detect_tests.rs"]
mod tests;
