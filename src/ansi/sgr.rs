//! SGR (Select Graphic Rendition) parsing: escape sequences to [`Style`] runs.
//!
//! [`parse_sgr_spans`] is the inverse of the writer in [`output`](super::output):
//! it takes text that already carries SGR escapes — captured program output, a
//! log line from a colored library — and reports the styled runs, so the caller
//! can draw it as real styled text instead of as escape-stripped plain text.
//!
//! # Offsets
//!
//! The returned ranges index the text **with every escape sequence removed**,
//! not the input string. That is the form a cell buffer draws, so the console
//! can slice its stripped text with a range directly; ranges over the input
//! would make every caller re-scan the escapes to translate them back, which is
//! the same scan this parser already does. The two scans use one shared
//! `skip_escape`, so the offsets here and the offsets in
//! [`strip_ansi_sequences`] agree by construction.
//!
//! The spans tile the stripped text in order: no gaps, no overlaps, no empty
//! ranges. Text before the first escape is reported with an empty style, so a
//! caller can draw span by span without a separate case for the leading run.
//!
//! # Coverage
//!
//! Only parameters that [`Style`] can represent are applied: reset, the
//! bold/dim/italic/underline/blink/inverse/hidden/strikethrough attributes and
//! their off-codes, the basic and bright colors, and the 256-color and truecolor
//! forms of `38`/`48` with either `;` or `:` separators. Everything else — fonts,
//! double underline, underline color, framing, ideogram marks — is skipped
//! along with its parameters, so an unrepresentable code never leaks its
//! arguments into the next code.

use std::borrow::Cow;
use std::ops::Range;

use crate::color::Rgba;
use crate::style::{Style, TextAttributes};

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;

/// Split `text` into the runs of visible text that share one [`Style`].
///
/// Ranges index `text` with all escape sequences removed (see the module docs),
/// and tile that stripped text in order with no gaps or empty ranges. A string
/// with no escapes yields one span covering all of it with [`Style::NONE`].
///
/// Unknown, private, and unrepresentable sequences are skipped: they contribute
/// no span and leave the running style alone.
///
/// # Examples
///
/// ```
/// use cellblit::ansi::parse_sgr_spans;
/// use cellblit::Rgba;
///
/// let spans = parse_sgr_spans("ok \x1b[31mfail\x1b[0m");
/// assert_eq!(spans.len(), 2);
/// assert_eq!(spans[0].0, 0..3);
/// assert_eq!(spans[1].0, 3..7);
/// assert_eq!(spans[1].1.fg, Some(Rgba::from_256_color(1)));
/// ```
#[must_use]
pub fn parse_sgr_spans(text: &str) -> Vec<(Range<usize>, Style)> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut style = Style::NONE;
    // Bytes of stripped text emitted so far, and where the current run began.
    let mut visible = 0usize;
    let mut span_start = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == ESC {
            if visible > span_start {
                spans.push((span_start..visible, style));
            }
            let end = skip_escape(bytes, i);
            if let Some(params) = sgr_params(&bytes[i..end]) {
                apply_sgr(&mut style, &params);
            }
            i = end;
            span_start = visible;
        } else if let Some(end) = skip_c1_escape(bytes, i) {
            if visible > span_start {
                spans.push((span_start..visible, style));
            }
            i = end;
            span_start = visible;
        } else {
            i += 1;
            visible += 1;
        }
    }

    if visible > span_start {
        spans.push((span_start..visible, style));
    }
    spans
}

/// Index just past the escape sequence starting at `start` (which must hold
/// `ESC`). Returns `bytes.len()` for a sequence that never terminates, so an
/// escape cut off at the end of the text is dropped whole.
///
/// Shared with [`strip_ansi_sequences`] so that stripping and span parsing
/// agree on exactly which bytes are invisible.
///
/// When `bytes` comes from a `&str`, the returned index is always a character
/// boundary. Callers slice text with it — `strip_ansi_sequences` copies
/// `text[..index]` and the console slices the stripped text with the span
/// ranges built from it — and slicing inside a character panics, which under
/// `panic = "abort"` kills the process with the terminal still in raw mode.
/// Every byte of an escape sequence is ASCII, so the scanner stops at the first
/// non-ASCII byte instead of stepping over it. The one exception is U+009C, the
/// C1 string terminator, which ends a string sequence and is consumed whole.
///
/// Malformed sequences end the way a terminal ends them, which is also how
/// upstream's stripper reads them: an `ESC` anywhere starts the next sequence,
/// and a C0 control or `DEL` inside a CSI does not end it.
fn skip_csi_body(bytes: &[u8], mut i: usize) -> usize {
    // CAN and SUB cancel a control sequence.
    const CAN: u8 = 0x18;
    const SUB: u8 = 0x1a;

    while let Some(&b) = bytes.get(i) {
        match b {
            CAN | SUB | 0x40..=0x7e => return i + 1,
            ESC | 0x80..=0xff => return i,
            _ => i += 1,
        }
    }
    i
}

fn skip_string_body(bytes: &[u8], mut i: usize) -> usize {
    while let Some(&b) = bytes.get(i) {
        match b {
            BEL => return i + 1,
            ESC if bytes.get(i + 1) == Some(&b'\\') => return i + 2,
            ESC => return i,
            // U+009C is `C2 9C` in UTF-8.
            0xc2 if bytes.get(i + 1) == Some(&0x9c) => return i + 2,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// If `bytes[start..]` begins with a UTF-8 C1 control-sequence or
/// control-string introducer (U+009B CSI, U+0090 DCS, U+0098 SOS, U+009D OSC,
/// U+009E PM, U+009F APC), return the byte index just past the sequence.
fn skip_c1_escape(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&0xc2) {
        return None;
    }
    match bytes.get(start + 1) {
        Some(&0x9b) => Some(skip_csi_body(bytes, start + 2)),
        Some(&0x90 | &0x98 | &0x9d | &0x9e | &0x9f) => Some(skip_string_body(bytes, start + 2)),
        _ => None,
    }
}

pub(crate) fn skip_escape(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    match bytes.get(i) {
        None => bytes.len(),
        Some(b'[') => {
            // CSI: parameter and intermediate bytes, then one final byte. A C0
            // control or `DEL` inside is executed or ignored by a terminal and
            // does not end the sequence; CAN and SUB cancel it and go with it.
            skip_csi_body(bytes, i + 1)
        }
        // String sequences: OSC, DCS, SOS, PM, APC. Terminated by BEL or by
        // ST, which is `ESC \` or U+009C. Any other `ESC` ends the string too
        // and starts the next sequence.
        Some(b']' | b'P' | b'X' | b'^' | b'_') => skip_string_body(bytes, i + 1),
        // Intermediates then a final byte, e.g. `ESC ( B`.
        Some(0x20..=0x2f) => {
            while matches!(bytes.get(i), Some(0x20..=0x2f)) {
                i += 1;
            }
            // Only an ASCII byte can be the final byte of an escape sequence. A
            // non-ASCII one starts the text that follows a truncated sequence,
            // and stepping over it would land inside a character. An `ESC`
            // starts the next sequence.
            if matches!(bytes.get(i), Some(&b) if b.is_ascii() && b != ESC) {
                i += 1;
            }
            i
        }
        // A C0 control, `ESC` included, or `DEL` cannot end an escape
        // sequence. Drop the `ESC` alone, as upstream's stripper does: in
        // `ESC ESC [31m` the second `ESC` starts the real sequence, and in
        // `ESC LF` the line feed stays as text.
        Some(0x00..=0x1f | 0x7f) => start + 1,
        // Any other two-byte escape, e.g. `ESC c`.
        Some(b) if b.is_ascii() => i + 1,
        // `ESC` followed by a non-ASCII byte is not an escape sequence at all:
        // it is a stray `ESC` in front of ordinary text, which captured program
        // output does carry. Drop the `ESC` alone and leave the character to be
        // read as text; `start + 1` is the character's first byte, so it is a
        // boundary.
        Some(_) => start + 1,
    }
}

/// Remove ANSI escape sequences from `text`, as upstream `stripAnsiSequences`
/// does.
///
/// CSI sequences, OSC, DCS, SOS, PM, and APC strings, and short escapes such as
/// `ESC ( B` are removed; a sequence cut off at the end of the text is removed
/// whole. The scanner is the one [`parse_sgr_spans`] walks, so a span offset and
/// an offset into the stripped text name the same character. Paste text and
/// the log console strip through this function.
///
/// Returns `text` borrowed exactly when it holds no `ESC` byte. Otherwise the
/// result is a new string with capacity for all of `text`.
///
/// Upstream strips with the runtime's function: `Bun.stripANSI` under Bun,
/// and the `strip-ansi` 7.1.2 regular expression under Node. This function
/// follows `Bun.stripANSI`. The Node regular expression is cruder, and it
/// disagrees with Bun on many inputs, well-formed DCS and APC strings among
/// them; this function does not follow it.
///
/// This function and `Bun.stripANSI` agree on well-formed sequences and on
/// the malformed ones a terminal recovers from. They differ on these inputs:
///
/// - A non-ASCII character inside a CSI, or after `ESC` and its intermediate
///   bytes, ends the sequence and stays as text. Bun removes it and the text
///   up to the next final byte.
/// - An escape with several intermediate bytes, such as `ESC $ ( B`, is
///   removed through its final byte. Bun keeps the final byte.
/// - DCS, SOS, PM, and APC strings also end at `BEL`.
/// - The C1 introducers U+0090, U+0098, U+009B, U+009D, U+009E, and U+009F
///   are text. Both upstream runtimes strip U+009B.
///
/// U+009C ends a string here as it does under Bun.
#[must_use]
pub fn strip_ansi_sequences(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    if !bytes.contains(&ESC) && !bytes.contains(&0xc2) {
        return Cow::Borrowed(text);
    }
    let mut out = String::new();
    let mut copied = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let end = if bytes[i] == ESC {
            Some(skip_escape(bytes, i))
        } else {
            skip_c1_escape(bytes, i)
        };
        let Some(mut end) = end else {
            i += 1;
            continue;
        };
        if out.is_empty() {
            out.reserve(bytes.len());
        }
        out.push_str(&text[copied..i]);
        while !text.is_char_boundary(end) {
            end += 1;
        }
        i = end;
        copied = end;
    }
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[copied..]);
    Cow::Owned(out)
}

/// The parameters of one SGR sequence.
///
/// SGR parameters are separated by `;`; each may carry `:`-separated
/// sub-parameters (ITU T.416), which is the second spelling of the extended
/// color forms. Values are stored per `;`-group so `38;5;9` and `38:5:9` can be
/// told apart, and an omitted value is `None` — SGR reads it as the default.
#[derive(Debug, Default)]
struct SgrParams {
    values: Vec<Option<u16>>,
    /// Index into `values` where each `;`-group starts.
    starts: Vec<usize>,
}

impl SgrParams {
    /// Number of `;`-separated groups.
    fn len(&self) -> usize {
        self.starts.len()
    }

    /// Whether the sequence carried no parameters at all (`ESC[m`).
    fn is_empty(&self) -> bool {
        self.starts.is_empty()
    }

    /// The sub-parameters of group `index`, or an empty slice past the end.
    fn group(&self, index: usize) -> &[Option<u16>] {
        let Some(&start) = self.starts.get(index) else {
            return &[];
        };
        let end = self
            .starts
            .get(index + 1)
            .copied()
            .unwrap_or(self.values.len());
        &self.values[start..end]
    }

    /// The leading value of group `index`, treating an omitted value as 0.
    fn code(&self, index: usize) -> Option<u16> {
        self.group(index).first().map(|v| v.unwrap_or(0))
    }
}

/// The parameters of `sequence` when it is an SGR sequence, else `None`.
///
/// `sequence` is a whole escape sequence starting at `ESC`. Anything that is not
/// a CSI ending in `m`, and any CSI carrying private or intermediate bytes, is
/// rejected so it is skipped rather than half-applied.
fn sgr_params(sequence: &[u8]) -> Option<SgrParams> {
    if sequence.len() < 3 || sequence[1] != b'[' || *sequence.last()? != b'm' {
        return None;
    }
    parse_params(&sequence[2..sequence.len() - 1])
}

/// Parse the parameter bytes of an SGR sequence, or `None` if they hold
/// anything but digits and the `;`/`:` separators.
fn parse_params(bytes: &[u8]) -> Option<SgrParams> {
    let mut params = SgrParams::default();
    if bytes.is_empty() {
        return Some(params);
    }
    params.starts.push(0);
    let mut current: Option<u32> = None;
    for &b in bytes {
        match b {
            b'0'..=b'9' => {
                let digit = u32::from(b - b'0');
                // Saturating: an absurd number becomes an unknown code, which is
                // skipped, rather than wrapping into a code we would apply.
                current = Some(
                    current
                        .unwrap_or(0)
                        .saturating_mul(10)
                        .saturating_add(digit),
                );
            }
            b':' => params.values.push(take_value(&mut current)),
            b';' => {
                params.values.push(take_value(&mut current));
                params.starts.push(params.values.len());
            }
            _ => return None,
        }
    }
    params.values.push(take_value(&mut current));
    Some(params)
}

/// Take the accumulated value, clamped into the `u16` the parameter table uses.
fn take_value(current: &mut Option<u32>) -> Option<u16> {
    current.take().map(|n| u16::try_from(n).unwrap_or(u16::MAX))
}

/// Apply one SGR sequence to the running style.
fn apply_sgr(style: &mut Style, params: &SgrParams) {
    // `ESC[m` is `ESC[0m`.
    if params.is_empty() {
        *style = Style::NONE;
        return;
    }

    let mut index = 0usize;
    while index < params.len() {
        let group = params.group(index);
        let Some(code) = params.code(index) else {
            index += 1;
            continue;
        };
        let mut advance = 1usize;
        match code {
            0 => *style = Style::NONE,
            1 => style.attributes.insert(TextAttributes::BOLD),
            2 => style.attributes.insert(TextAttributes::DIM),
            3 => style.attributes.insert(TextAttributes::ITALIC),
            // `4:0` turns underline off; every other underline style collapses
            // onto the single underline flag we can render.
            4 => {
                if group.get(1).copied().flatten() == Some(0) {
                    style.attributes.remove(TextAttributes::UNDERLINE);
                } else {
                    style.attributes.insert(TextAttributes::UNDERLINE);
                }
            }
            5 | 6 => style.attributes.insert(TextAttributes::BLINK),
            7 => style.attributes.insert(TextAttributes::INVERSE),
            8 => style.attributes.insert(TextAttributes::HIDDEN),
            9 => style.attributes.insert(TextAttributes::STRIKETHROUGH),
            // 22 clears both intensities, as in ECMA-48.
            22 => style
                .attributes
                .remove(TextAttributes::BOLD | TextAttributes::DIM),
            23 => style.attributes.remove(TextAttributes::ITALIC),
            24 => style.attributes.remove(TextAttributes::UNDERLINE),
            25 => style.attributes.remove(TextAttributes::BLINK),
            27 => style.attributes.remove(TextAttributes::INVERSE),
            28 => style.attributes.remove(TextAttributes::HIDDEN),
            29 => style.attributes.remove(TextAttributes::STRIKETHROUGH),
            30..=37 => style.fg = Some(palette(code - 30)),
            39 => style.fg = None,
            40..=47 => style.bg = Some(palette(code - 40)),
            49 => style.bg = None,
            90..=97 => style.fg = Some(palette(code - 90 + 8)),
            100..=107 => style.bg = Some(palette(code - 100 + 8)),
            // Extended color. 58 (underline color) is parsed only so its
            // arguments are consumed: leaving `58;5;9` half-read would apply
            // the `5` as blink and the `9` as strikethrough.
            38 | 48 | 58 => {
                let (color, consumed) = extended_color(params, index);
                advance = consumed;
                match (code, color) {
                    (38, Some(rgba)) => style.fg = Some(rgba),
                    (48, Some(rgba)) => style.bg = Some(rgba),
                    _ => {}
                }
            }
            // Unrepresentable or unknown: fonts, double underline, framing,
            // ideogram marks, superscripts. Skipped without touching the style.
            _ => {}
        }
        index += advance;
    }
}

/// Read an extended-color parameter starting at group `index`.
///
/// Returns the color (`None` when the form is unrepresentable or malformed) and
/// how many `;`-groups it consumed. A malformed form consumes the rest of the
/// sequence so its leftover numbers are never read as further SGR codes.
fn extended_color(params: &SgrParams, index: usize) -> (Option<Rgba>, usize) {
    let group = params.group(index);
    let remaining = params.len() - index;

    // `38:5:n` / `38:2:r:g:b` — everything inside one `;`-group.
    if group.len() > 1 {
        let color = match group[1].unwrap_or(0) {
            5 => group.get(2).copied().flatten().map(palette),
            2 => {
                // `38:2:r:g:b`, or `38:2:<colorspace>:r:g:b` from T.416.
                let base = if group.len() >= 6 { 3 } else { 2 };
                rgb(
                    group.get(base).copied().flatten(),
                    group.get(base + 1).copied().flatten(),
                    group.get(base + 2).copied().flatten(),
                )
            }
            _ => None,
        };
        return (color, 1);
    }

    // `38;5;n` / `38;2;r;g;b` — the arguments are separate `;`-groups.
    match params.code(index + 1) {
        Some(5) if remaining >= 3 => (params.code(index + 2).map(palette), 3),
        Some(2) if remaining >= 5 => (
            rgb(
                params.code(index + 2),
                params.code(index + 3),
                params.code(index + 4),
            ),
            5,
        ),
        // Truncated or unknown color kind: swallow the remainder.
        _ => (None, remaining),
    }
}

/// A basic or 256-color palette index as a color.
fn palette(index: u16) -> Rgba {
    Rgba::from_256_color(u8::try_from(index).unwrap_or(u8::MAX))
}

/// A truecolor triple, or `None` when a component is missing or out of range.
fn rgb(r: Option<u16>, g: Option<u16>, b: Option<u16>) -> Option<Rgba> {
    let component = |value: Option<u16>| u8::try_from(value?).ok();
    Some(Rgba::from_rgb_u8(
        component(r)?,
        component(g)?,
        component(b)?,
    ))
}

#[cfg(test)]
#[path = "sgr_tests.rs"]
mod tests;
