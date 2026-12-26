use super::DiffMark;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DiffView {
    /// One column: removals and additions interleaved in patch order.
    #[default]
    Unified,
    /// Two columns: the old file on the left, the new file on the right, each
    /// padded so the two stay level.
    Split,
}

/// Why a diff could not be parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffParseError {
    /// The text contains no `@@` hunk header, so it is not a unified diff.
    NoHunks,
    /// A hunk header was present but its line ranges could not be read.
    MalformedHunkHeader(String),
}

impl std::fmt::Display for DiffParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoHunks => write!(f, "no unified diff hunks found"),
            Self::MalformedHunkHeader(header) => {
                write!(f, "malformed hunk header: {header}")
            }
        }
    }
}

impl std::error::Error for DiffParseError {}

/// One hunk of a unified patch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// First line number this hunk covers in the old file, 1-based.
    pub old_start: usize,
    /// How many old-file lines the hunk covers.
    pub old_lines: usize,
    /// First line number this hunk covers in the new file, 1-based.
    pub new_start: usize,
    /// How many new-file lines the hunk covers.
    pub new_lines: usize,
    /// The hunk body, each line keeping its leading marker: a space for
    /// context, `-` for a removal, `+` for an addition, `\` for the
    /// no-newline note.
    pub lines: Vec<String>,
}

/// One file's worth of a unified patch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Patch {
    /// The `---` path, if the patch carried one.
    pub old_file: Option<String>,
    /// The `+++` path, if the patch carried one.
    pub new_file: Option<String>,
    /// The hunks, in patch order.
    pub hunks: Vec<Hunk>,
}

/// One row of a laid-out diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffRow {
    /// The line's text, with its diff marker already stripped.
    pub content: String,
    /// The number to show in the gutter, or `None` for a padding row that
    /// belongs to neither file.
    pub line_number: Option<usize>,
    /// Whether the row was added or removed. `None` for context and padding.
    pub mark: Option<DiffMark>,
    /// Whether this row is the first of a hunk.
    pub hunk_start: bool,
}

impl DiffRow {
    /// A padding row: no text, no number, no mark. Split view inserts one on
    /// whichever side has fewer lines in a change block, so the two sides stay
    /// level.
    pub(crate) fn padding() -> Self {
        Self {
            content: String::new(),
            line_number: None,
            mark: None,
            hunk_start: false,
        }
    }
}

/// Read the first file's patch out of unified diff text.
///
/// Anything before the first `@@` header is header material: the `---` and
/// `+++` paths are kept and the rest is skipped. A second file's `---`/`+++`
/// pair ends the patch, matching upstream, which takes only the first entry
/// its parser returns.
///
/// # Errors
///
/// [`DiffParseError::NoHunks`] when the text has no hunk header at all, and
/// [`DiffParseError::MalformedHunkHeader`] when one is present but its ranges
/// cannot be read.
pub fn parse_patch(diff: &str) -> Result<Patch, DiffParseError> {
    let mut patch = Patch::default();
    let mut remaining: (usize, usize) = (0, 0);

    for line in diff.lines() {
        if remaining == (0, 0) {
            if line.starts_with("@@") {
                let (old_start, old_lines, new_start, new_lines) = parse_hunk_header(line)
                    .ok_or_else(|| DiffParseError::MalformedHunkHeader(line.to_owned()))?;
                remaining = (old_lines, new_lines);
                patch.hunks.push(Hunk {
                    old_start,
                    old_lines,
                    new_start,
                    new_lines,
                    lines: Vec::new(),
                });
                continue;
            }
            if patch.hunks.is_empty() {
                if let Some(path) = strip_file_header(line, "---") {
                    patch.old_file = Some(path.trim().to_owned());
                } else if let Some(path) = strip_file_header(line, "+++") {
                    patch.new_file = Some(path.trim().to_owned());
                }
            } else if line.starts_with("diff ") || strip_file_header(line, "---").is_some() {
                // A second file's header (space or tab after `---`, or `diff `)
                // ends the first file's patch.
                break;
            }
            continue;
        }

        if line.starts_with("@@") {
            return Err(DiffParseError::MalformedHunkHeader(format!(
                "hunk ended before line counts at {line}"
            )));
        }

        let Some(hunk) = patch.hunks.last_mut() else {
            return Err(DiffParseError::NoHunks);
        };

        let first = line.as_bytes().first().copied();
        let (kind, stored) = match first {
            // An empty line in a patch body is a context line whose trailing
            // space was stripped in transit.
            None => (b' ', String::from(" ")),
            Some(b'\\') => continue,
            Some(kind @ (b' ' | b'-' | b'+')) => (kind, line.to_owned()),
            Some(_) => {
                return Err(DiffParseError::MalformedHunkHeader(format!(
                    "unknown line in hunk: {line}"
                )));
            }
        };

        let (old_rem, new_rem) = &mut remaining;
        let fits = match kind {
            b' ' => *old_rem > 0 && *new_rem > 0,
            b'-' => *old_rem > 0,
            _ => *new_rem > 0,
        };
        if !fits {
            return Err(DiffParseError::MalformedHunkHeader(format!(
                "line does not fit hunk counts: {line}"
            )));
        }
        if kind != b'+' {
            *old_rem -= 1;
        }
        if kind != b'-' {
            *new_rem -= 1;
        }
        hunk.lines.push(stored);
    }

    if remaining != (0, 0) {
        return Err(DiffParseError::MalformedHunkHeader(
            "hunk ended before its line counts".to_owned(),
        ));
    }

    if patch.hunks.is_empty() {
        return Err(DiffParseError::NoHunks);
    }

    Ok(patch)
}

fn strip_file_header<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(marker)?;
    if rest.starts_with([' ', '\t']) {
        Some(&rest[1..])
    } else {
        None
    }
}

/// Read `@@ -old_start,old_lines +new_start,new_lines @@` into its four
/// numbers. The counts are optional in the format and default to 1.
fn parse_hunk_header(header: &str) -> Option<(usize, usize, usize, usize)> {
    let body = header.strip_prefix("@@")?;
    let body = body.split("@@").next()?;
    let mut ranges = body.split_whitespace();

    let old = ranges.next()?.strip_prefix('-')?;
    let new = ranges.next()?.strip_prefix('+')?;

    let (old_start, old_lines) = parse_range(old)?;
    let (new_start, new_lines) = parse_range(new)?;
    Some((old_start, old_lines, new_start, new_lines))
}

fn parse_range(range: &str) -> Option<(usize, usize)> {
    let mut parts = range.split(',');
    let start = parts.next()?.parse().ok()?;
    let count = parts.next().map_or(Some(1), |count| count.parse().ok())?;
    Some((start, count))
}

/// Lay a patch out as one interleaved column.
///
/// A removal takes its number from the old file and an addition from the new
/// one. A context line takes the *new* file's number, which is what makes the
/// column read as the new file with the removals spliced back in. The
/// no-newline note produces no row.
#[must_use]
pub fn unified_rows(patch: &Patch) -> Vec<DiffRow> {
    let mut rows: Vec<DiffRow> = Vec::new();

    for hunk in &patch.hunks {
        let hunk_start = rows.len();
        let mut old_line = hunk.old_start;
        let mut new_line = hunk.new_start;

        for line in &hunk.lines {
            let (marker, content) = split_marker(line);
            match marker {
                '+' => {
                    rows.push(DiffRow {
                        content: content.to_owned(),
                        line_number: Some(new_line),
                        mark: Some(DiffMark::Added),
                        hunk_start: false,
                    });
                    new_line += 1;
                }
                '-' => {
                    rows.push(DiffRow {
                        content: content.to_owned(),
                        line_number: Some(old_line),
                        mark: Some(DiffMark::Removed),
                        hunk_start: false,
                    });
                    old_line += 1;
                }
                ' ' => {
                    rows.push(DiffRow {
                        content: content.to_owned(),
                        line_number: Some(new_line),
                        mark: None,
                        hunk_start: false,
                    });
                    old_line += 1;
                    new_line += 1;
                }
                _ => {}
            }
        }

        if let Some(row) = rows.get_mut(hunk_start) {
            row.hunk_start = true;
        }
    }

    rows
}

/// Lay a patch out as two columns, old on the left and new on the right.
///
/// Consecutive removals and additions are collected into one change block and
/// paired positionally: the first removal faces the first addition, and
/// whichever side runs out first is padded so the two columns stay level. The
/// two vectors always have the same length.
#[must_use]
pub fn split_rows(patch: &Patch) -> (Vec<DiffRow>, Vec<DiffRow>) {
    let mut left: Vec<DiffRow> = Vec::new();
    let mut right: Vec<DiffRow> = Vec::new();

    for hunk in &patch.hunks {
        let hunk_start = left.len();
        let mut old_line = hunk.old_start;
        let mut new_line = hunk.new_start;
        let mut index = 0;

        while index < hunk.lines.len() {
            let (marker, content) = split_marker(&hunk.lines[index]);

            if marker == ' ' {
                left.push(DiffRow {
                    content: content.to_owned(),
                    line_number: Some(old_line),
                    mark: None,
                    hunk_start: false,
                });
                right.push(DiffRow {
                    content: content.to_owned(),
                    line_number: Some(new_line),
                    mark: None,
                    hunk_start: false,
                });
                old_line += 1;
                new_line += 1;
                index += 1;
                continue;
            }

            if marker == '\\' {
                index += 1;
                continue;
            }

            let mut removes: Vec<DiffRow> = Vec::new();
            let mut adds: Vec<DiffRow> = Vec::new();

            while index < hunk.lines.len() {
                let (marker, content) = split_marker(&hunk.lines[index]);
                if marker == ' ' || marker == '\\' {
                    break;
                }

                match marker {
                    '-' => {
                        removes.push(DiffRow {
                            content: content.to_owned(),
                            line_number: Some(old_line),
                            mark: Some(DiffMark::Removed),
                            hunk_start: false,
                        });
                        old_line += 1;
                    }
                    '+' => {
                        adds.push(DiffRow {
                            content: content.to_owned(),
                            line_number: Some(new_line),
                            mark: Some(DiffMark::Added),
                            hunk_start: false,
                        });
                        new_line += 1;
                    }
                    _ => {}
                }
                index += 1;
            }

            let paired = removes.len().max(adds.len());
            let mut removes = removes.into_iter();
            let mut adds = adds.into_iter();
            for _ in 0..paired {
                left.push(removes.next().unwrap_or_else(DiffRow::padding));
                right.push(adds.next().unwrap_or_else(DiffRow::padding));
            }
        }

        // Marked after the block loop so a padding row inserted at the top of a
        // hunk cannot swallow the anchor.
        if let Some(row) = left.get_mut(hunk_start) {
            row.hunk_start = true;
        }
    }

    (left, right)
}

/// Split a patch body line into its marker and its text.
///
/// An empty line has no marker; it is a context line whose trailing space was
/// stripped somewhere in transit, which is common enough in pasted patches to
/// be worth handling rather than dropping the line.
fn split_marker(line: &str) -> (char, &str) {
    let mut chars = line.chars();
    chars
        .next()
        .map_or((' ', ""), |marker| (marker, chars.as_str()))
}
