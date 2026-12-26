//! Unicode utilities for grapheme handling and display width.

mod bidi;
mod grapheme;
mod normalize;
mod search;
mod width;

pub use bidi::{
    BidiInfo, Direction, get_base_direction, get_bidi_embedding_levels, reorder_for_display,
    resolve_bidi,
};
pub use grapheme::{
    GraphemeIndicesWithMethod, GraphemeInfo, GraphemeIterator, find_grapheme_boundary,
    grapheme_indices, grapheme_indices_with_method, grapheme_info, graphemes,
    graphemes_with_method, is_ascii_only, split_graphemes_with_widths,
};
pub use normalize::{compare_normalized, is_normalized_nfc, normalize_nfc, normalize_nfd};
pub use search::{
    BreakType, LineBreakResult, TabStopResult, WrapBreakResult, allows_wrap_break_between,
    calculate_text_width, find_line_breaks, find_position_by_display_width, find_position_by_width,
    find_tab_stops, find_wrap_breaks, find_wrap_position, get_prev_grapheme_start,
    is_ascii_only_fast, is_cjk_word_char, is_cjk_wrap_break_punct, is_line_closing_punctuation,
    is_printable_ascii_only,
};
pub use width::{
    WidthMethod, WidthProfile, WidthProfileError, ZWJ, clear_width_overrides, display_width,
    display_width_char, display_width_char_with_method, display_width_with_method,
    get_width_override, is_terminal_control, set_width_method, set_width_override, text_width,
    width_method,
};

pub(crate) use width::apply_detected_width_method;
pub(crate) use width::{control_notation_glyph, control_notation_width};

pub(crate) fn with_width_profile<T>(profile: &WidthProfile, operation: impl FnOnce() -> T) -> T {
    width::with_width_profile(profile, operation)
}

pub(crate) fn with_width_method<T>(method: WidthMethod, operation: impl FnOnce() -> T) -> T {
    width::with_width_method(method, operation)
}

/// The one `char` of `text`, or `None` when it holds none or several.
///
/// It reads two scalars at most, where `text.chars().count() == 1` walks the
/// whole string; the draw paths call this once per grapheme.
pub(crate) fn sole_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) => Some(ch),
        _ => None,
    }
}

pub(crate) fn has_active_width_profile() -> bool {
    width::has_active_width_profile()
}

pub(crate) fn has_width_overrides() -> bool {
    width::has_width_overrides()
}

pub(crate) fn has_active_char_overrides() -> bool {
    width::has_active_char_overrides()
}
