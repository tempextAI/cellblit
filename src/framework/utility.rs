//! Strict terminal utility-class resolver.
//!
//! The bounded public contract is implemented by framework-host workcell WC-2.

use std::fmt;

use crate::color::Rgba;
use crate::retained::{BoxBorderStyle, BoxWidgetOptions, RenderableOptions};

/// Maximum accepted UTF-8 byte length for a terminal class string.
pub const MAX_CLASS_BYTES: usize = 4_096;

/// Maximum accepted number of ASCII-whitespace-separated class tokens.
pub const MAX_CLASS_TOKENS: usize = 128;

/// Existing retained options produced by the terminal utility resolver.
#[derive(Clone, Debug, Default)]
pub struct TerminalClassStyle {
    /// Options shared by retained renderables.
    pub renderable: RenderableOptions,
    /// Options consumed by retained box renderables.
    pub box_widget: BoxWidgetOptions,
}

/// A strict terminal utility-class parsing failure.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TerminalClassError {
    /// The complete class string exceeded [`MAX_CLASS_BYTES`].
    InputTooLong {
        /// UTF-8 byte length of the rejected class string.
        bytes: usize,
        /// Largest accepted byte length, [`MAX_CLASS_BYTES`].
        max: usize,
    },
    /// The class string contained more than [`MAX_CLASS_TOKENS`] tokens.
    TooManyTokens {
        /// Number of tokens in the rejected class string.
        count: usize,
        /// Largest accepted token count, [`MAX_CLASS_TOKENS`].
        max: usize,
    },
    /// A token does not belong to the documented terminal utility grammar.
    UnknownToken {
        /// The rejected token as written.
        token: String,
    },
    /// A recognized token family had no value after its separator.
    MissingValue {
        /// The rejected token as written, such as `left-`.
        token: String,
    },
    /// A geometry token did not contain a documented decimal integer.
    InvalidInteger {
        /// The rejected token as written, prefix included.
        token: String,
    },
    /// A geometry integer could not be represented by its target type.
    IntegerOutOfRange {
        /// The rejected token as written, prefix included.
        token: String,
    },
    /// A color token was neither an exact named color nor an exact hex color.
    InvalidColor {
        /// The rejected token as written, prefix included.
        token: String,
    },
}

impl fmt::Display for TerminalClassError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLong { bytes, max } => {
                write!(
                    formatter,
                    "terminal class input is {bytes} bytes; maximum is {max}"
                )
            }
            Self::TooManyTokens { count, max } => {
                write!(
                    formatter,
                    "terminal class input has {count} tokens; maximum is {max}"
                )
            }
            Self::UnknownToken { token } => {
                write!(formatter, "unknown terminal class token {token:?}")
            }
            Self::MissingValue { token } => {
                write!(
                    formatter,
                    "terminal class token {token:?} is missing a value"
                )
            }
            Self::InvalidInteger { token } => {
                write!(
                    formatter,
                    "terminal class token {token:?} has an invalid integer"
                )
            }
            Self::IntegerOutOfRange { token } => {
                write!(formatter, "terminal class token {token:?} is out of range")
            }
            Self::InvalidColor { token } => {
                write!(
                    formatter,
                    "terminal class token {token:?} has an invalid color"
                )
            }
        }
    }
}

impl std::error::Error for TerminalClassError {}

/// Resolve bounded terminal utility classes into existing retained options.
///
/// Tokens are separated by ASCII whitespace and applied from left to right.
/// Unknown or malformed tokens reject the complete input.
pub fn resolve_terminal_classes(classes: &str) -> Result<TerminalClassStyle, TerminalClassError> {
    let byte_count = classes.len();
    if byte_count > MAX_CLASS_BYTES {
        return Err(TerminalClassError::InputTooLong {
            bytes: byte_count,
            max: MAX_CLASS_BYTES,
        });
    }

    let token_count = class_tokens(classes).count();
    if token_count > MAX_CLASS_TOKENS {
        return Err(TerminalClassError::TooManyTokens {
            count: token_count,
            max: MAX_CLASS_TOKENS,
        });
    }

    let mut style = TerminalClassStyle::default();
    for token in class_tokens(classes) {
        apply_token(&mut style, token)?;
    }
    Ok(style)
}

fn class_tokens(classes: &str) -> impl Iterator<Item = &str> {
    classes
        .split(is_class_separator)
        .filter(|token| !token.is_empty())
}

const fn is_class_separator(character: char) -> bool {
    matches!(
        character,
        ' ' | '\t' | '\n' | '\u{000b}' | '\u{000c}' | '\r'
    )
}

fn apply_token(style: &mut TerminalClassStyle, token: &str) -> Result<(), TerminalClassError> {
    match token {
        "visible" => style.renderable.visible = true,
        "hidden" => style.renderable.visible = false,
        "font-bold" => style.renderable.bold = true,
        "font-normal" => style.renderable.bold = false,
        "italic" => style.renderable.italic = true,
        "not-italic" => style.renderable.italic = false,
        "underline" => style.renderable.underline = true,
        "no-underline" => style.renderable.underline = false,
        "line-through" => style.renderable.strikethrough = true,
        "no-line-through" => style.renderable.strikethrough = false,
        "dim" => style.renderable.dim = true,
        "not-dim" => style.renderable.dim = false,
        "blink" => style.renderable.blink = true,
        "not-blink" => style.renderable.blink = false,
        "border" => style.box_widget.border = true,
        "border-none" => style.box_widget.border = false,
        "border-single" => set_border_style(style, BoxBorderStyle::Single),
        "border-double" => set_border_style(style, BoxBorderStyle::Double),
        "border-round" => set_border_style(style, BoxBorderStyle::Round),
        "border-bold" => set_border_style(style, BoxBorderStyle::Bold),
        "border-ascii" => set_border_style(style, BoxBorderStyle::Ascii),
        "fill" => style.box_widget.should_fill = true,
        "no-fill" => style.box_widget.should_fill = false,
        _ => return apply_valued_token(style, token),
    }
    Ok(())
}

const fn set_border_style(style: &mut TerminalClassStyle, border_style: BoxBorderStyle) {
    style.box_widget.border = true;
    style.box_widget.border_style = border_style;
}

fn apply_valued_token(
    style: &mut TerminalClassStyle,
    token: &str,
) -> Result<(), TerminalClassError> {
    if let Some(value) = token.strip_prefix("left-") {
        style.renderable.left = parse_signed_integer(token, value)?;
        return Ok(());
    }
    if let Some(value) = token.strip_prefix("top-") {
        style.renderable.top = parse_signed_integer(token, value)?;
        return Ok(());
    }
    if let Some(value) = token.strip_prefix("w-") {
        style.renderable.width = Some(parse_unsigned_integer(token, value)?);
        return Ok(());
    }
    if let Some(value) = token.strip_prefix("h-") {
        style.renderable.height = Some(parse_unsigned_integer(token, value)?);
        return Ok(());
    }
    if let Some(value) = token.strip_prefix("z-") {
        style.renderable.z_index = parse_signed_integer(token, value)?;
        return Ok(());
    }
    if let Some(value) = token.strip_prefix("text-") {
        style.renderable.fg = Some(parse_color(token, value)?);
        return Ok(());
    }
    if let Some(value) = token.strip_prefix("bg-") {
        let color = parse_color(token, value)?;
        style.renderable.bg = Some(color);
        style.box_widget.background_color = Some(color);
        return Ok(());
    }
    if let Some(value) = token.strip_prefix("border-") {
        style.box_widget.border_color = Some(parse_color(token, value)?);
        return Ok(());
    }

    Err(TerminalClassError::UnknownToken {
        token: token.to_owned(),
    })
}

fn parse_signed_integer(token: &str, value: &str) -> Result<i32, TerminalClassError> {
    require_value(token, value)?;
    if !is_signed_decimal(value) {
        return Err(TerminalClassError::InvalidInteger {
            token: token.to_owned(),
        });
    }

    let parsed = value
        .parse::<i64>()
        .map_err(|_| TerminalClassError::IntegerOutOfRange {
            token: token.to_owned(),
        })?;
    i32::try_from(parsed).map_err(|_| TerminalClassError::IntegerOutOfRange {
        token: token.to_owned(),
    })
}

fn parse_unsigned_integer(token: &str, value: &str) -> Result<u32, TerminalClassError> {
    require_value(token, value)?;
    if !is_unsigned_decimal(value) {
        return Err(TerminalClassError::InvalidInteger {
            token: token.to_owned(),
        });
    }

    let parsed = value
        .parse::<u64>()
        .map_err(|_| TerminalClassError::IntegerOutOfRange {
            token: token.to_owned(),
        })?;
    u32::try_from(parsed).map_err(|_| TerminalClassError::IntegerOutOfRange {
        token: token.to_owned(),
    })
}

fn require_value(token: &str, value: &str) -> Result<(), TerminalClassError> {
    if value.is_empty() {
        return Err(TerminalClassError::MissingValue {
            token: token.to_owned(),
        });
    }
    Ok(())
}

fn is_signed_decimal(value: &str) -> bool {
    let Some((&first, rest)) = value.as_bytes().split_first() else {
        return false;
    };
    if first == b'-' {
        !rest.is_empty() && rest.iter().all(u8::is_ascii_digit)
    } else {
        first.is_ascii_digit() && rest.iter().all(u8::is_ascii_digit)
    }
}

fn is_unsigned_decimal(value: &str) -> bool {
    !value.is_empty() && value.as_bytes().iter().all(u8::is_ascii_digit)
}

fn parse_color(token: &str, value: &str) -> Result<Rgba, TerminalClassError> {
    require_value(token, value)?;
    named_color(value)
        .or_else(|| parse_hex_color(value))
        .ok_or_else(|| TerminalClassError::InvalidColor {
            token: token.to_owned(),
        })
}

fn named_color(value: &str) -> Option<Rgba> {
    match value {
        "black" => Some(Rgba::BLACK),
        "white" => Some(Rgba::WHITE),
        "red" => Some(Rgba::RED),
        "green" => Some(Rgba::GREEN),
        "yellow" => Some(Rgba::from_rgb_u8(255, 255, 0)),
        "blue" => Some(Rgba::BLUE),
        "magenta" => Some(Rgba::from_rgb_u8(255, 0, 255)),
        "cyan" => Some(Rgba::from_rgb_u8(0, 255, 255)),
        _ => None,
    }
}

fn parse_hex_color(value: &str) -> Option<Rgba> {
    let hex = value.strip_prefix('#')?;
    let bytes = hex.as_bytes();
    match bytes.len() {
        6 => Some(Rgba::from_rgb_u8(
            decode_hex_byte(bytes, 0)?,
            decode_hex_byte(bytes, 2)?,
            decode_hex_byte(bytes, 4)?,
        )),
        8 => Some(Rgba::from_rgba_u8(
            decode_hex_byte(bytes, 0)?,
            decode_hex_byte(bytes, 2)?,
            decode_hex_byte(bytes, 4)?,
            decode_hex_byte(bytes, 6)?,
        )),
        _ => None,
    }
}

fn decode_hex_byte(bytes: &[u8], offset: usize) -> Option<u8> {
    let high = bytes.get(offset).copied().and_then(hex_nibble)?;
    let low_offset = offset.checked_add(1)?;
    let low = bytes.get(low_offset).copied().and_then(hex_nibble)?;
    Some(high * 16 + low)
}

const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(classes: &str) -> Result<TerminalClassStyle, String> {
        resolve_terminal_classes(classes).map_err(|error| error.to_string())
    }

    fn rejected(classes: &str) -> Result<TerminalClassError, String> {
        match resolve_terminal_classes(classes) {
            Ok(_) => Err(format!(
                "expected terminal classes {classes:?} to be rejected"
            )),
            Err(error) => Ok(error),
        }
    }

    fn assert_formatted_token_is_escaped(error: &TerminalClassError, token: &str) {
        let rendered = format!("{error}");
        let escaped_token = format!("{token:?}");
        assert!(rendered.contains(escaped_token.as_str()));

        for untrusted in ['\u{1b}', '\u{7}', '\u{7f}', '\u{009d}', '\n', '\u{202e}'] {
            let code_point = u32::from(untrusted);
            assert!(
                !rendered.contains(untrusted),
                "formatted error retained unsafe character U+{code_point:04X}"
            );
        }
    }

    #[test]
    fn resolves_every_supported_family() -> Result<(), String> {
        let style = resolved(
            "left--2 top-3 w-80 h-24 z--1 hidden text-red bg-#00ff0080 \
             font-bold italic underline line-through dim blink \
             border-double border-cyan fill",
        )?;

        assert_eq!(style.renderable.left, -2);
        assert_eq!(style.renderable.top, 3);
        assert_eq!(style.renderable.width, Some(80));
        assert_eq!(style.renderable.height, Some(24));
        assert_eq!(style.renderable.z_index, -1);
        assert!(!style.renderable.visible);
        assert_eq!(style.renderable.fg, Some(Rgba::RED));
        assert_eq!(
            style.renderable.bg,
            Some(Rgba::from_rgba_u8(0, 255, 0, 128))
        );
        assert_eq!(style.renderable.bg, style.box_widget.background_color);
        assert!(style.renderable.bold);
        assert!(style.renderable.italic);
        assert!(style.renderable.underline);
        assert!(style.renderable.strikethrough);
        assert!(style.renderable.dim);
        assert!(style.renderable.blink);
        assert!(style.box_widget.border);
        assert_eq!(style.box_widget.border_style, BoxBorderStyle::Double);
        assert_eq!(
            style.box_widget.border_color,
            Some(Rgba::from_rgb_u8(0, 255, 255))
        );
        assert!(style.box_widget.should_fill);
        Ok(())
    }

    #[test]
    fn rejects_unknown_malformed_and_overflowing_tokens() -> Result<(), String> {
        assert!(matches!(
            rejected("flex")?,
            TerminalClassError::UnknownToken { .. }
        ));
        assert!(matches!(
            rejected("left-")?,
            TerminalClassError::MissingValue { .. }
        ));
        assert!(matches!(
            rejected("left-two")?,
            TerminalClassError::InvalidInteger { .. }
        ));
        assert!(matches!(
            rejected("w--1")?,
            TerminalClassError::InvalidInteger { .. }
        ));
        assert!(matches!(
            rejected("left-2147483648")?,
            TerminalClassError::IntegerOutOfRange { .. }
        ));
        assert!(matches!(
            rejected("w-4294967296")?,
            TerminalClassError::IntegerOutOfRange { .. }
        ));
        Ok(())
    }

    #[test]
    fn enforces_exact_input_bounds() -> Result<(), String> {
        let exact_bytes = format!("visible{}", " ".repeat(MAX_CLASS_BYTES - "visible".len()));
        assert_eq!(exact_bytes.len(), MAX_CLASS_BYTES);
        resolved(&exact_bytes)?;

        let overlong = "é".repeat(MAX_CLASS_BYTES / "é".len() + 1);
        let overlong_bytes = overlong.len();
        assert!(overlong_bytes > MAX_CLASS_BYTES);
        assert_eq!(
            rejected(&overlong)?,
            TerminalClassError::InputTooLong {
                bytes: overlong_bytes,
                max: MAX_CLASS_BYTES,
            }
        );

        let exact_tokens = vec!["visible"; MAX_CLASS_TOKENS].join(" ");
        resolved(&exact_tokens)?;
        let too_many_tokens = vec!["visible"; MAX_CLASS_TOKENS + 1].join(" ");
        assert_eq!(
            rejected(&too_many_tokens)?,
            TerminalClassError::TooManyTokens {
                count: MAX_CLASS_TOKENS + 1,
                max: MAX_CLASS_TOKENS,
            }
        );

        let separated = resolved("hidden\u{000b}visible\u{000c}font-bold")?;
        assert!(separated.renderable.visible);
        assert!(separated.renderable.bold);

        let non_ascii_whitespace = "visible\u{00a0}hidden";
        assert_eq!(
            rejected(non_ascii_whitespace)?,
            TerminalClassError::UnknownToken {
                token: non_ascii_whitespace.to_owned(),
            }
        );
        Ok(())
    }

    #[test]
    fn applies_left_to_right_precedence() -> Result<(), String> {
        let style = resolved(
            "left-1 left--2 top-1 top-2 w-1 w-2 h-1 h-2 z-1 z--2 \
             hidden visible text-red text-blue bg-black bg-white \
             font-bold font-normal italic not-italic underline no-underline \
             line-through no-line-through dim not-dim blink not-blink \
             border-double border-none border-red border fill no-fill",
        )?;

        assert_eq!(style.renderable.left, -2);
        assert_eq!(style.renderable.top, 2);
        assert_eq!(style.renderable.width, Some(2));
        assert_eq!(style.renderable.height, Some(2));
        assert_eq!(style.renderable.z_index, -2);
        assert!(style.renderable.visible);
        assert_eq!(style.renderable.fg, Some(Rgba::BLUE));
        assert_eq!(style.renderable.bg, Some(Rgba::WHITE));
        assert_eq!(style.box_widget.background_color, Some(Rgba::WHITE));
        assert!(!style.renderable.bold);
        assert!(!style.renderable.italic);
        assert!(!style.renderable.underline);
        assert!(!style.renderable.strikethrough);
        assert!(!style.renderable.dim);
        assert!(!style.renderable.blink);
        assert!(style.box_widget.border);
        assert_eq!(style.box_widget.border_style, BoxBorderStyle::Double);
        assert_eq!(style.box_widget.border_color, Some(Rgba::RED));
        assert!(!style.box_widget.should_fill);
        Ok(())
    }

    #[test]
    fn apply_token_rejects_unknown_token_directly() {
        let mut style = TerminalClassStyle::default();
        assert!(matches!(
            apply_token(&mut style, "unknown"),
            Err(TerminalClassError::UnknownToken { ref token }) if token == "unknown"
        ));
    }

    #[test]
    fn apply_valued_token_rejects_unknown_token_directly() {
        let mut style = TerminalClassStyle::default();
        assert!(matches!(
            apply_valued_token(&mut style, "unknown"),
            Err(TerminalClassError::UnknownToken { ref token }) if token == "unknown"
        ));
    }

    #[test]
    fn integer_parsers_reject_missing_and_invalid_values_directly() {
        assert!(matches!(
            parse_signed_integer("left-", ""),
            Err(TerminalClassError::MissingValue { ref token }) if token == "left-"
        ));
        assert!(matches!(
            parse_unsigned_integer("w--1", "-1"),
            Err(TerminalClassError::InvalidInteger { ref token }) if token == "w--1"
        ));
    }

    #[test]
    fn require_value_rejects_empty_value_directly() {
        assert!(matches!(
            require_value("left-", ""),
            Err(TerminalClassError::MissingValue { ref token }) if token == "left-"
        ));
    }

    #[test]
    fn parse_color_rejects_unknown_color_directly() {
        assert!(matches!(
            parse_color("text-purple", "purple"),
            Err(TerminalClassError::InvalidColor { ref token }) if token == "text-purple"
        ));
    }

    #[test]
    fn formats_untrusted_class_error_values_safely() -> Result<(), String> {
        let token = "\u{1b}]0;unsafe\u{7}\u{7f}\u{009d}\n\u{202e}".to_owned();
        let errors = [
            TerminalClassError::UnknownToken {
                token: token.clone(),
            },
            TerminalClassError::MissingValue {
                token: token.clone(),
            },
            TerminalClassError::InvalidInteger {
                token: token.clone(),
            },
            TerminalClassError::IntegerOutOfRange {
                token: token.clone(),
            },
            TerminalClassError::InvalidColor {
                token: token.clone(),
            },
        ];

        for error in errors {
            assert_formatted_token_is_escaped(&error, &token);
        }

        let resolver_token = "unknown\u{1b}]\u{009d}\u{202e}\u{7f}";
        let resolver_error = rejected(resolver_token)?;
        assert!(matches!(
            &resolver_error,
            TerminalClassError::UnknownToken { .. }
        ));
        assert_formatted_token_is_escaped(&resolver_error, resolver_token);
        Ok(())
    }

    #[test]
    fn resolves_exact_named_and_hex_colors() -> Result<(), String> {
        let named = [
            ("black", Rgba::BLACK),
            ("white", Rgba::WHITE),
            ("red", Rgba::RED),
            ("green", Rgba::GREEN),
            ("yellow", Rgba::from_rgb_u8(255, 255, 0)),
            ("blue", Rgba::BLUE),
            ("magenta", Rgba::from_rgb_u8(255, 0, 255)),
            ("cyan", Rgba::from_rgb_u8(0, 255, 255)),
        ];
        for (name, expected) in named {
            let style = resolved(&format!("text-{name}"))?;
            assert_eq!(style.renderable.fg, Some(expected));
        }

        let rgb = resolved("text-#aBcDeF")?;
        assert_eq!(rgb.renderable.fg, Some(Rgba::from_rgb_u8(171, 205, 239)));
        let rgba = resolved("text-#ABCDEF01")?;
        assert_eq!(
            rgba.renderable.fg,
            Some(Rgba::from_rgba_u8(171, 205, 239, 1))
        );
        Ok(())
    }

    #[test]
    fn preserves_border_and_fill_no_op_states() -> Result<(), String> {
        let style = resolved("fill border-double border-none border-red")?;
        assert!(style.box_widget.should_fill);
        assert_eq!(style.box_widget.background_color, None);
        assert!(!style.box_widget.border);
        assert_eq!(style.box_widget.border_style, BoxBorderStyle::Double);
        assert_eq!(style.box_widget.border_color, Some(Rgba::RED));

        let enabled = resolved("border-none border-red border")?;
        assert!(enabled.box_widget.border);
        assert_eq!(enabled.box_widget.border_style, BoxBorderStyle::Single);
        assert_eq!(enabled.box_widget.border_color, Some(Rgba::RED));
        Ok(())
    }

    #[test]
    fn resolves_every_border_style() -> Result<(), String> {
        let cases = [
            ("border-single", BoxBorderStyle::Single),
            ("border-double", BoxBorderStyle::Double),
            ("border-round", BoxBorderStyle::Round),
            ("border-bold", BoxBorderStyle::Bold),
            ("border-ascii", BoxBorderStyle::Ascii),
        ];
        for (token, expected) in cases {
            let style = resolved(token)?;
            assert!(style.box_widget.border);
            assert_eq!(style.box_widget.border_style, expected);
        }
        Ok(())
    }

    #[test]
    fn accepts_geometry_boundaries_and_leading_zeroes() -> Result<(), String> {
        let style = resolved("left--2147483648 top-2147483647 z--0 w-4294967295 h-0000000001")?;
        assert_eq!(style.renderable.left, i32::MIN);
        assert_eq!(style.renderable.top, i32::MAX);
        assert_eq!(style.renderable.z_index, 0);
        assert_eq!(style.renderable.width, Some(u32::MAX));
        assert_eq!(style.renderable.height, Some(1));
        Ok(())
    }

    #[test]
    fn rejects_invalid_colors_and_browser_only_tokens() -> Result<(), String> {
        for classes in ["text-#fff", "bg-#GG0000", "border-purple", "text-RED"] {
            assert!(matches!(
                rejected(classes)?,
                TerminalClassError::InvalidColor { .. }
            ));
        }
        for classes in [
            "flex",
            "grid",
            "m-1",
            "hover:text-red",
            "sm:hidden",
            "[color:red]",
            "!font-bold",
        ] {
            assert!(matches!(
                rejected(classes)?,
                TerminalClassError::UnknownToken { .. }
            ));
        }
        Ok(())
    }

    #[test]
    fn empty_input_returns_exact_defaults() -> Result<(), String> {
        for classes in ["", " \t\r\n"] {
            let style = resolved(classes)?;
            assert_eq!(style.renderable.left, 0);
            assert_eq!(style.renderable.top, 0);
            assert_eq!(style.renderable.width, None);
            assert_eq!(style.renderable.height, None);
            assert!(style.renderable.visible);
            assert_eq!(style.renderable.fg, None);
            assert_eq!(style.renderable.bg, None);
            assert!(!style.box_widget.border);
            assert_eq!(style.box_widget.border_style, BoxBorderStyle::Single);
            assert_eq!(style.box_widget.background_color, None);
            assert_eq!(style.box_widget.border_color, None);
            assert!(!style.box_widget.should_fill);
        }
        Ok(())
    }
}
