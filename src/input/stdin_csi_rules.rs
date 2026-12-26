//! Byte rules of the stdin parser's scanner (`stdin-parser.ts` in
//! `src/lib/` of `anomalyco/opentui`, core).

use super::stdin_types::{StdinParserProtocolContext, StdinResponseProtocol};

/// Number of bytes in the UTF-8 character that starts with `first`:
/// upstream `utf8SequenceLength`.
///
/// Returns 0 for a byte that does not start a UTF-8 character (0x80-0xC1
/// and 0xF5-0xFF); the parser reads such a byte as a legacy high byte.
pub(super) const fn utf8_sequence_length(first: u8) -> u8 {
    match first {
        0x00..=0x7F => 1,
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => 0,
    }
}

/// The escape byte that starts every sequence.
pub(super) const ESC: u8 = 0x1B;

/// Whether `sequence` is a whole SGR mouse report, `ESC [ < Ps ; Ps ; Ps`
/// then `M` or `m` with three digit groups: upstream `isMouseSgrSequence`.
pub(super) fn is_mouse_sgr_sequence(sequence: &[u8]) -> bool {
    let [ESC, b'[', b'<', body @ .., last] = sequence else {
        return false;
    };
    if sequence.len() < 7 || !matches!(last, b'M' | b'm') {
        return false;
    }

    let mut part = 0_u8;
    let mut has_digit = false;
    for &byte in body {
        if byte.is_ascii_digit() {
            has_digit = true;
            continue;
        }
        if byte == b';' && has_digit && part < 2 {
            part += 1;
            has_digit = false;
            continue;
        }
        return false;
    }
    part == 2 && has_digit
}

/// Whether `sequence` is `ESC [`, one or more digits and `$`: the rxvt form
/// of a shifted function key. Replaces upstream `RXVT_DOLLAR_CSI_RE`.
///
/// Standard CSI reads `$` as an intermediate byte, so without this check
/// the parser would wait for a final byte that never comes.
pub(super) fn is_rxvt_dollar_csi(sequence: &[u8]) -> bool {
    match sequence {
        [ESC, b'[', digits @ .., b'$'] => {
            !digits.is_empty() && digits.iter().all(u8::is_ascii_digit)
        }
        _ => false,
    }
}

/// Counts of a parametric CSI unit (`ESC [ Ps ...`): upstream
/// `ParametricCsiLike` / `Shape`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ParametricCsi {
    /// Semicolons read after the first parameter: 0, 1 or 2.
    pub(super) semicolons: u8,
    /// Colon-separated fields in the current parameter: 1 to 3.
    pub(super) segments: u8,
    /// Whether the current field holds a digit.
    pub(super) has_digit: bool,
    /// Value of the first parameter, or of its kitty codepoint.
    pub(super) first_param_value: Option<u32>,
}

/// Parse CSI parameter bytes read before any `;` into a `ParametricCsi` with
/// `semicolons: 0` (upstream PR #2207).
///
/// Accepts a decimal number, or (with `kitty_keyboard` enabled) a decimal
/// codepoint followed by up to two `:`-separated alternate-key fields where
/// each `:` follows a digit.
pub(super) fn parse_pre_semicolon_parametric_csi(
    params: &[u8],
    kitty_keyboard: bool,
) -> Option<ParametricCsi> {
    if params.is_empty() {
        return None;
    }
    if let Some(value) = parse_positive_decimal_prefix(params) {
        return Some(ParametricCsi {
            semicolons: 0,
            segments: 1,
            has_digit: true,
            first_param_value: Some(value),
        });
    }
    if !kitty_keyboard {
        return None;
    }
    let mut parts = params.split(|&byte| byte == b':');
    let first = parts.next()?;
    let codepoint = parse_positive_decimal_prefix(first)?;
    let mut segments: u8 = 1;
    let mut has_digit = true;
    for part in parts {
        if !has_digit || segments >= 3 {
            return None;
        }
        if !part.iter().all(u8::is_ascii_digit) {
            return None;
        }
        segments += 1;
        has_digit = !part.is_empty();
    }
    Some(ParametricCsi {
        semicolons: 0,
        segments,
        has_digit,
        first_param_value: Some(codepoint),
    })
}

/// The value of `digits` read as a decimal number, or `None` when it is
/// empty or holds a byte that is not a digit: upstream
/// `parsePositiveDecimalPrefix`.
///
/// A value past `u32::MAX` stays at `u32::MAX`; upstream keeps a large
/// inexact number, and neither is ever 1 or 4, the values the scanner
/// checks.
pub(super) fn parse_positive_decimal_prefix(digits: &[u8]) -> Option<u32> {
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let value = digits.iter().fold(0_u32, |value, &digit| {
        value
            .saturating_mul(10)
            .saturating_add(u32::from(digit - b'0'))
    });
    Some(value)
}

/// The kitty codepoint at the start of a first field like `97:65`: upstream
/// `parseKittyFirstFieldCodepoint`.
///
/// `None` when the field has no colon, the codepoint is not a number, or a
/// byte after the first colon is neither a digit nor a colon.
pub(super) fn parse_kitty_first_field_codepoint(field: &[u8]) -> Option<u32> {
    let first_colon = field.iter().position(|&byte| byte == b':')?;
    let (codepoint, rest) = field.split_at(first_colon);
    let codepoint = parse_positive_decimal_prefix(codepoint)?;
    rest.iter()
        .all(|&byte| byte == b':' || byte.is_ascii_digit())
        .then_some(codepoint)
}

/// The reply protocol of a parametric CSI unit that ends with `final_byte`:
/// upstream `classifyParametricCsiProtocol`.
///
/// `ESC [ row ; column R` is a cursor report; every other form is plain CSI.
pub(super) fn classify_parametric_csi_protocol(
    csi: ParametricCsi,
    final_byte: u8,
) -> StdinResponseProtocol {
    if final_byte == b'R' && csi.semicolons == 1 && csi.segments == 1 && csi.has_digit {
        return StdinResponseProtocol::Cpr;
    }
    StdinResponseProtocol::Csi
}

/// Whether the unit can still be a kitty `u` key: upstream `canStillBeKittyU`
/// (including prefixes cut before their first `;`, upstream PR #2207).
const fn can_still_be_kitty_u(_csi: ParametricCsi) -> bool {
    true
}

/// Whether the unit can still be a kitty special key (`~` or `A`-`Z` with a
/// field like `1:2`): upstream `canStillBeKittySpecial`.
fn can_still_be_kitty_special(csi: ParametricCsi) -> bool {
    csi.semicolons == 1 && csi.segments > 1
}

/// Whether the unit can still be an explicit-width cursor report
/// (`ESC [ 1 ; col R`): upstream `canStillBeExplicitWidthCpr`.
fn can_still_be_explicit_width_cpr(csi: ParametricCsi) -> bool {
    csi.first_param_value == Some(1) && csi.semicolons <= 1 && csi.segments == 1
}

/// Whether the unit can still be the startup cursor report: upstream
/// `canStillBeStartupCursorCpr`.
fn can_still_be_startup_cursor_cpr(csi: ParametricCsi) -> bool {
    csi.semicolons <= 1 && csi.segments == 1
}

/// Whether the unit can still be a pixel resolution reply
/// (`ESC [ 4 ; h ; w t`): upstream `canStillBePixelResolution`.
fn can_still_be_pixel_resolution(csi: ParametricCsi) -> bool {
    csi.first_param_value == Some(4) && csi.semicolons <= 2 && csi.segments == 1
}

/// Whether `bytes` is a start of `ESC [ 4 ; height ; width t`: upstream
/// `canStillBePixelResolutionPrefix`.
pub(super) fn can_still_be_pixel_resolution_prefix(bytes: &[u8]) -> bool {
    const FIXED_PREFIX: [u8; 4] = [ESC, b'[', b'4', b';'];
    if bytes
        .iter()
        .zip(FIXED_PREFIX)
        .any(|(&byte, want)| byte != want)
    {
        return false;
    }
    let Some(rest) = bytes
        .get(FIXED_PREFIX.len()..)
        .filter(|rest| !rest.is_empty())
    else {
        return !bytes.is_empty();
    };

    let height = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let Some((&separator, rest)) = rest.get(height..).and_then(<[u8]>::split_first) else {
        return height > 0;
    };
    if height == 0 || separator != b';' {
        return false;
    }

    let width = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
    match rest.get(width) {
        None => true,
        Some(&last) => width > 0 && last == b't',
    }
}

/// Whether the timeout leaves the unit waiting rather than emitting it,
/// because a flag in `context` says a reply of this shape may still come:
/// upstream `canDeferParametricCsi`.
pub(super) fn can_defer_parametric_csi(
    csi: ParametricCsi,
    context: StdinParserProtocolContext,
) -> bool {
    (context.kitty_keyboard_enabled
        && (can_still_be_kitty_u(csi) || can_still_be_kitty_special(csi)))
        || (context.explicit_width_cpr_active && can_still_be_explicit_width_cpr(csi))
        || (context.startup_cursor_cpr_active && can_still_be_startup_cursor_cpr(csi))
        || (context.pixel_resolution_query_active && can_still_be_pixel_resolution(csi))
}

/// Whether `byte` ends a deferred unit as a reply a flag in `context` waits
/// for: upstream `canCompleteDeferredParametricCsi`.
pub(super) fn can_complete_deferred_parametric_csi(
    csi: ParametricCsi,
    byte: u8,
    context: StdinParserProtocolContext,
) -> bool {
    if context.kitty_keyboard_enabled {
        if csi.has_digit && byte == b'u' {
            return true;
        }
        if csi.has_digit
            && csi.semicolons == 1
            && csi.segments > 1
            && (byte == b'~' || byte.is_ascii_uppercase())
        {
            return true;
        }
    }

    if context.explicit_width_cpr_active
        && csi.has_digit
        && csi.first_param_value == Some(1)
        && csi.semicolons == 1
        && byte == b'R'
    {
        return true;
    }

    if context.startup_cursor_cpr_active && csi.has_digit && csi.semicolons == 1 && byte == b'R' {
        return true;
    }

    context.pixel_resolution_query_active
        && csi.has_digit
        && csi.first_param_value == Some(4)
        && csi.semicolons == 2
        && byte == b't'
}

/// Counts of a private reply unit (`ESC [ ? Ps ; ...`): upstream
/// `PrivateReplyCsiLike`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct PrivateReplyCsi {
    /// Semicolons read after `?`. It stops at `u32::MAX`; only a count above
    /// zero is checked.
    pub(super) semicolons: u32,
    /// Whether the current parameter holds a digit.
    pub(super) has_digit: bool,
    /// Whether the current parameter ends with `$`, as in the mode report
    /// `ESC [ ? 2026 ; 2 $ y`.
    pub(super) saw_dollar: bool,
}

/// Whether the timeout leaves a private reply unit waiting rather than
/// emitting it: upstream `canDeferPrivateReplyCsi`.
pub(super) fn can_defer_private_reply_csi(context: StdinParserProtocolContext) -> bool {
    context.private_capability_replies_active
}

/// Whether `byte` ends a deferred private reply unit as a whole reply:
/// upstream `canCompleteDeferredPrivateReplyCsi`.
pub(super) fn can_complete_deferred_private_reply_csi(
    reply: PrivateReplyCsi,
    byte: u8,
    context: StdinParserProtocolContext,
) -> bool {
    if !context.private_capability_replies_active {
        return false;
    }
    if reply.saw_dollar {
        return reply.has_digit && byte == b'y';
    }
    match byte {
        b'c' => reply.has_digit || reply.semicolons > 0,
        b'n' => reply.has_digit,
        _ => reply.has_digit && byte == b'u',
    }
}
