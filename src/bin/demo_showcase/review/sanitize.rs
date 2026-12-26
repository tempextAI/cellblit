//! Unicode-scalar sanitization for repository-controlled review text.

use cellblit::unicode::display_width;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReviewTextIngress {
    Path,
    DiffRow,
    Status,
    Search,
    Diagnostic,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SanitizedSegment {
    Literal(String),
    NamedControlMarker { scalar: char, marker: &'static str },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CheckedCellText {
    ingress: ReviewTextIngress,
    segments: Vec<SanitizedSegment>,
    flattened: String,
    display_width: usize,
}

impl CheckedCellText {
    pub(super) const fn ingress(&self) -> ReviewTextIngress {
        self.ingress
    }

    pub(super) fn segments(&self) -> &[SanitizedSegment] {
        &self.segments
    }

    /// Flattened text whose scalar assertion and width calculation have passed.
    pub(super) fn checked_text(&self) -> &str {
        &self.flattened
    }

    pub(super) const fn display_width(&self) -> usize {
        self.display_width
    }
}

pub(super) fn sanitize_review_text(ingress: ReviewTextIngress, input: &str) -> CheckedCellText {
    sanitize_review_fragments(ingress, &[input])
}

pub(super) fn sanitize_review_fragments(
    ingress: ReviewTextIngress,
    fragments: &[&str],
) -> CheckedCellText {
    let mut segments = Vec::new();
    for fragment in fragments {
        for scalar in fragment.chars() {
            if let Some(marker) = unsafe_scalar_marker(scalar) {
                segments.push(SanitizedSegment::NamedControlMarker { scalar, marker });
            } else if let Some(SanitizedSegment::Literal(literal)) = segments.last_mut() {
                literal.push(scalar);
            } else {
                segments.push(SanitizedSegment::Literal(scalar.to_string()));
            }
        }
    }
    let mut flattened = String::new();
    for segment in &segments {
        match segment {
            SanitizedSegment::Literal(literal) => flattened.push_str(literal),
            SanitizedSegment::NamedControlMarker { marker, .. } => flattened.push_str(marker),
        }
    }
    let display_width = display_width(&flattened);
    CheckedCellText {
        ingress,
        segments,
        flattened,
        display_width,
    }
}

const C0_MARKERS: [&str; 32] = [
    "<C0:NUL>", "<C0:SOH>", "<C0:STX>", "<C0:ETX>", "<C0:EOT>", "<C0:ENQ>", "<C0:ACK>", "<C0:BEL>",
    "<C0:BS>", "<C0:HT>", "<C0:LF>", "<C0:VT>", "<C0:FF>", "<C0:CR>", "<C0:SO>", "<C0:SI>",
    "<C0:DLE>", "<C0:DC1>", "<C0:DC2>", "<C0:DC3>", "<C0:DC4>", "<C0:NAK>", "<C0:SYN>", "<C0:ETB>",
    "<C0:CAN>", "<C0:EM>", "<C0:SUB>", "<C0:ESC>", "<C0:FS>", "<C0:GS>", "<C0:RS>", "<C0:US>",
];

const C1_MARKERS: [&str; 32] = [
    "<C1:PAD>",
    "<C1:HOP>",
    "<C1:BPH>",
    "<C1:NBH>",
    "<C1:IND>",
    "<C1:NEL>",
    "<C1:SSA>",
    "<C1:ESA>",
    "<C1:HTS>",
    "<C1:HTJ>",
    "<C1:VTS>",
    "<C1:PLD>",
    "<C1:PLU>",
    "<C1:RI>",
    "<C1:SS2>",
    "<C1:SS3>",
    "<C1:DCS>",
    "<C1:PU1>",
    "<C1:PU2>",
    "<C1:STS>",
    "<C1:CCH>",
    "<C1:MW>",
    "<C1:SPA>",
    "<C1:EPA>",
    "<C1:SOS>",
    "<C1:SGCI>",
    "<C1:SCI>",
    "<C1:CSI>",
    "<C1:ST>",
    "<C1:OSC>",
    "<C1:PM>",
    "<C1:APC>",
];

const FORMAT_AND_BIDI_MARKERS: [(char, &str); 25] = [
    ('\u{00AD}', "<FORMAT:SOFT-HYPHEN>"),
    ('\u{061C}', "<BIDI:ALM>"),
    ('\u{180E}', "<FORMAT:MONGOLIAN-VOWEL-SEPARATOR>"),
    ('\u{200B}', "<FORMAT:ZWSP>"),
    ('\u{200E}', "<BIDI:LRM>"),
    ('\u{200F}', "<BIDI:RLM>"),
    ('\u{202A}', "<BIDI:LRE>"),
    ('\u{202B}', "<BIDI:RLE>"),
    ('\u{202C}', "<BIDI:PDF>"),
    ('\u{202D}', "<BIDI:LRO>"),
    ('\u{202E}', "<BIDI:RLO>"),
    ('\u{2060}', "<FORMAT:WORD-JOINER>"),
    ('\u{2066}', "<BIDI:LRI>"),
    ('\u{2067}', "<BIDI:RLI>"),
    ('\u{2068}', "<BIDI:FSI>"),
    ('\u{2069}', "<BIDI:PDI>"),
    ('\u{206A}', "<FORMAT:INHIBIT-SYMMETRIC-SWAPPING>"),
    ('\u{206B}', "<FORMAT:ACTIVATE-SYMMETRIC-SWAPPING>"),
    ('\u{206C}', "<FORMAT:INHIBIT-ARABIC-FORM-SHAPING>"),
    ('\u{206D}', "<FORMAT:ACTIVATE-ARABIC-FORM-SHAPING>"),
    ('\u{206E}', "<FORMAT:NATIONAL-DIGIT-SHAPES>"),
    ('\u{206F}', "<FORMAT:NOMINAL-DIGIT-SHAPES>"),
    ('\u{3164}', "<FORMAT:HANGUL-FILLER>"),
    ('\u{FEFF}', "<FORMAT:BOM>"),
    ('\u{FFA0}', "<FORMAT:HALFWIDTH-HANGUL-FILLER>"),
];

const fn lookup_format_marker(scalar: char) -> Option<&'static str> {
    let mut index = 0;
    while index < FORMAT_AND_BIDI_MARKERS.len() {
        let (candidate, marker) = FORMAT_AND_BIDI_MARKERS[index];
        if candidate == scalar {
            return Some(marker);
        }
        index += 1;
    }
    None
}

const fn unsafe_scalar_marker(scalar: char) -> Option<&'static str> {
    let code = scalar as u32;
    match code {
        0x0000..=0x001F => Some(C0_MARKERS[code as usize]),
        0x007F => Some("<DEL>"),
        0x0080..=0x009F => Some(C1_MARKERS[(code - 0x0080) as usize]),
        _ => lookup_format_marker(scalar),
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::io;

    use super::*;

    type TestResult<T = ()> = Result<T, Box<dyn Error>>;

    #[test]
    fn sanitizer_contract_matrix() -> TestResult {
        let ingress_cases = [
            (ReviewTextIngress::Path, "src/\u{1b}[31m.rs"),
            (ReviewTextIngress::DiffRow, "+value\u{009d}title"),
            (ReviewTextIngress::Status, "ready\u{7f}"),
            (ReviewTextIngress::Search, "term\u{202e}txt"),
            (ReviewTextIngress::Diagnostic, "bad\u{061c}input"),
        ];
        for (ingress, input) in ingress_cases {
            let sanitized = sanitize_review_text(ingress, input);
            ensure(sanitized.ingress() == ingress, "ingress identity preserved")?;
            ensure(
                sanitized.checked_text() != input,
                "unsafe scalar made visible",
            )?;
            ensure(
                sanitized.display_width() == display_width(sanitized.checked_text()),
                "width follows the checked flattened text",
            )?;
        }

        for (scalar, marker) in [
            ('\u{0000}', "<C0:NUL>"),
            ('\u{001b}', "<C0:ESC>"),
            ('\u{007f}', "<DEL>"),
            ('\u{0080}', "<C1:PAD>"),
            ('\u{0090}', "<C1:DCS>"),
            ('\u{009b}', "<C1:CSI>"),
            ('\u{009d}', "<C1:OSC>"),
            ('\u{009f}', "<C1:APC>"),
            ('\u{00ad}', "<FORMAT:SOFT-HYPHEN>"),
            ('\u{061c}', "<BIDI:ALM>"),
            ('\u{180e}', "<FORMAT:MONGOLIAN-VOWEL-SEPARATOR>"),
            ('\u{200b}', "<FORMAT:ZWSP>"),
            ('\u{200e}', "<BIDI:LRM>"),
            ('\u{200f}', "<BIDI:RLM>"),
            ('\u{202a}', "<BIDI:LRE>"),
            ('\u{202e}', "<BIDI:RLO>"),
            ('\u{2060}', "<FORMAT:WORD-JOINER>"),
            ('\u{2066}', "<BIDI:LRI>"),
            ('\u{2069}', "<BIDI:PDI>"),
            ('\u{206a}', "<FORMAT:INHIBIT-SYMMETRIC-SWAPPING>"),
            ('\u{3164}', "<FORMAT:HANGUL-FILLER>"),
            ('\u{feff}', "<FORMAT:BOM>"),
            ('\u{ffa0}', "<FORMAT:HALFWIDTH-HANGUL-FILLER>"),
        ] {
            let sanitized = sanitize_review_text(ReviewTextIngress::DiffRow, &scalar.to_string());
            ensure(
                sanitized.checked_text() == marker,
                "scalar has its named marker",
            )?;
            ensure(
                matches!(
                    sanitized.segments(),
                    [SanitizedSegment::NamedControlMarker {
                        scalar: actual,
                        marker: actual_marker,
                    }] if *actual == scalar && *actual_marker == marker
                ),
                "named marker retains scalar identity",
            )?;
        }

        for value in (0x0000..=0x001F).chain(0x007F..=0x009F) {
            let scalar = char::from_u32(value)
                .ok_or_else(|| io::Error::other("contract scalar is invalid"))?;
            let input = scalar.to_string();
            let sanitized = sanitize_review_text(ReviewTextIngress::Diagnostic, &input);
            ensure(
                sanitized.checked_text() != input,
                "every C0, DEL, and C1 is visible",
            )?;
        }
        for value in [
            0x00AD, 0x061C, 0x180E, 0x200B, 0x200E, 0x200F, 0x202A, 0x202B, 0x202C, 0x202D, 0x202E,
            0x2060, 0x2066, 0x2067, 0x2068, 0x2069, 0x206A, 0x206B, 0x206C, 0x206D, 0x206E, 0x206F,
            0x3164, 0xFEFF, 0xFFA0,
        ] {
            let scalar = char::from_u32(value)
                .ok_or_else(|| io::Error::other("contract scalar is invalid"))?;
            let input = scalar.to_string();
            let sanitized = sanitize_review_text(ReviewTextIngress::Diagnostic, &input);
            ensure(
                sanitized.checked_text() != input,
                "every hidden format control is visible",
            )?;
        }

        let preserved = "שלום العربية А café 東京 👩\u{200d}💻 z\u{200c}z a\u{034f}b ☀\u{fe0f}";
        let sanitized = sanitize_review_text(ReviewTextIngress::DiffRow, preserved);
        ensure(
            sanitized.checked_text() == preserved,
            "valid RTL, UTF-8, joiners, and variation selectors survive unchanged",
        )?;

        for (fragments, protocol_prefix) in [
            (["\u{1b}", "[", "31m"], "\u{1b}["),
            (["\u{1b}", "]", "0;owned\u{7}"], "\u{1b}]"),
            (["\u{1b}", "P", "1;2|owned\u{1b}\\"], "\u{1b}P"),
        ] {
            ensure(
                fragments.concat().starts_with(protocol_prefix),
                "unsanitized fragments assemble a terminal protocol introducer",
            )?;
            let checked = sanitize_review_fragments(ReviewTextIngress::DiffRow, &fragments);
            ensure(
                !checked.checked_text().contains('\u{1b}'),
                "ESC cannot be reassembled",
            )?;
            ensure(
                !checked.checked_text().contains('\u{009b}'),
                "C1 CSI cannot survive",
            )?;
            ensure(
                !checked.checked_text().contains('\u{009d}'),
                "C1 OSC cannot survive",
            )?;
            ensure(
                !checked.checked_text().contains('\u{0090}'),
                "C1 DCS cannot survive",
            )?;
        }

        let marker_spelling = "<C0:ESC>";
        let typed =
            sanitize_review_fragments(ReviewTextIngress::Status, &[marker_spelling, "\u{1b}"]);
        ensure(
            typed.checked_text() == "<C0:ESC><C0:ESC>",
            "flattened checked text is available",
        )?;
        ensure(
            matches!(
                typed.segments(),
                [
                    SanitizedSegment::Literal(literal),
                    SanitizedSegment::NamedControlMarker {
                        scalar: '\u{1b}',
                        marker: "<C0:ESC>",
                    },
                ] if literal == marker_spelling
            ),
            "literal marker spelling remains distinct from a named marker",
        )?;

        Ok(())
    }

    fn ensure(condition: bool, message: &str) -> TestResult {
        if condition {
            Ok(())
        } else {
            Err(io::Error::other(message).into())
        }
    }
}
