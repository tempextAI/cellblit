//! Display width calculation for terminal rendering.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard};

use unicode_normalization::char::is_combining_mark;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::cell::GraphemeId;

/// Width calculation method for ambiguous-width characters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WidthMethod {
    /// POSIX-like wcwidth: ambiguous width = 1.
    #[default]
    WcWidth,
    /// Unicode East Asian Width: ambiguous width = 2.
    Unicode,
    /// Ghostty 1.3 and later's `unicode-wide` grapheme widths.
    ///
    /// Character widths, string fast paths, and grapheme segmentation match
    /// [`WidthMethod::WcWidth`]. Multi-character graphemes follow Ghostty's
    /// rule that a later visible code point makes the cluster at least two
    /// columns wide.
    UnicodeWide,
    /// Like [`WidthMethod::WcWidth`], but a zero-width-joiner sequence is
    /// measured as the sum of its components instead of as one cluster.
    ///
    /// Terminals behind tmux, and older terminals generally, ignore
    /// U+200D ZERO WIDTH JOINER and draw every component of an emoji ZWJ
    /// sequence separately. A family emoji measured as a single 2-column
    /// cluster then occupies 6 columns on screen and displaces everything
    /// after it on the line. Under this method `"\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}"`
    /// measures 6 columns, matching what such a terminal actually draws.
    ///
    /// Only ZWJ sequences change. Regional-indicator flags, skin-tone
    /// modifiers, combining marks, and ambiguous-width characters behave
    /// exactly as under [`WidthMethod::WcWidth`].
    NoZwj,
}

/// An immutable snapshot of terminal-width behavior.
///
/// Profiles freeze the width method, the complete override map, and whether
/// string widths use per-character semantics. Activating a profile is
/// thread-scoped and does not mutate the process-wide defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WidthProfile {
    method: WidthMethod,
    overrides: HashMap<char, usize>,
    per_character_strings: bool,
}

impl WidthProfile {
    /// Capture one coherent completed profile for this thread.
    ///
    /// Returns [`WidthProfileError::WidthTooLarge`] if any process-global
    /// override cannot fit in the seven cached-width bits of [`GraphemeId`].
    pub fn current() -> Result<Self, WidthProfileError> {
        if let Some(profile) = with_active_width_profile(Clone::clone) {
            return Ok(profile);
        }

        let (method, overrides, per_character_strings) = {
            let _state = lock_width_state();
            let per_character_strings = WIDTH_OVERRIDES_ENABLED.load(Ordering::Acquire);
            let overrides = if per_character_strings {
                WIDTH_OVERRIDES
                    .get()
                    .map_or_else(HashMap::new, |map| read_width_overrides(map).clone())
            } else {
                HashMap::new()
            };
            (global_width_method(), overrides, per_character_strings)
        };
        let max = usize::from(GraphemeId::MAX_WIDTH);
        if let Some(width) = overrides.values().copied().find(|width| *width > max) {
            return Err(WidthProfileError::WidthTooLarge { width, max });
        }
        Ok(Self {
            method,
            overrides,
            per_character_strings,
        })
    }

    /// Create a profile with no overrides.
    #[must_use]
    pub fn new(method: WidthMethod) -> Self {
        Self {
            method,
            overrides: HashMap::new(),
            per_character_strings: false,
        }
    }

    /// Return a new profile with one character-width override.
    pub fn try_with_override(
        &self,
        character: char,
        width: usize,
    ) -> Result<Self, WidthProfileError> {
        let max = usize::from(GraphemeId::MAX_WIDTH);
        if width > max {
            return Err(WidthProfileError::WidthTooLarge { width, max });
        }
        let mut profile = self.clone();
        profile.overrides.insert(character, width);
        profile.per_character_strings = true;
        Ok(profile)
    }

    /// Frozen width method.
    #[must_use]
    pub const fn method(&self) -> WidthMethod {
        self.method
    }

    /// Frozen override for `character`, if present.
    #[must_use]
    pub fn override_for(&self, character: char) -> Option<usize> {
        self.overrides.get(&character).copied()
    }

    /// Whether string widths are the sum of per-character widths.
    #[must_use]
    pub const fn uses_per_character_strings(&self) -> bool {
        self.per_character_strings
    }

    fn direct_char_width(&self, character: char) -> usize {
        if let Some(width) = self.override_for(character) {
            return width;
        }
        if character.is_ascii() && (' '..='~').contains(&character) {
            return 1;
        }
        if character < ' ' {
            return 0;
        }
        self.method_char_width(character)
    }

    fn method_char_width(&self, character: char) -> usize {
        if let Some(width) = self.override_for(character) {
            return width;
        }
        char_width_without_overrides(character, self.method)
    }

    fn string_width(&self, value: &str) -> usize {
        if self.per_character_strings {
            return value
                .chars()
                .map(|character| self.method_char_width(character))
                .fold(0_usize, usize::saturating_add);
        }
        string_width_without_overrides(value, self.method)
    }
}

/// Width-profile construction failures.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WidthProfileError {
    /// A cached cell width cannot fit in [`GraphemeId`].
    WidthTooLarge {
        /// The requested width in cells.
        width: usize,
        /// The largest width a cell can cache, [`GraphemeId::MAX_WIDTH`].
        max: usize,
    },
}

impl fmt::Display for WidthProfileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WidthTooLarge { width, max } => {
                write!(
                    formatter,
                    "width {width} exceeds cached-width maximum {max}"
                )
            }
        }
    }
}

impl std::error::Error for WidthProfileError {}

thread_local! {
    static ACTIVE_WIDTH_PROFILES: RefCell<Vec<WidthProfile>> = const { RefCell::new(Vec::new()) };
}

/// Process-wide count of active thread-scoped width profiles. When zero (the
/// common case), width queries skip TLS access and `RefCell` borrows entirely.
static ACTIVE_WIDTH_PROFILE_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Process-wide count of active thread-scoped width profiles carrying
/// character-width overrides (or per-character string semantics). Method-only
/// scopes (e.g., `WidthMethod::Unicode` or `UnicodeWide` without overrides)
/// leave this at zero so printable-ASCII fast paths stay enabled.
static ACTIVE_OVERRIDE_PROFILE_COUNT: AtomicUsize = AtomicUsize::new(0);

struct WidthProfileActivation {
    has_overrides: bool,
}

impl Drop for WidthProfileActivation {
    fn drop(&mut self) {
        ACTIVE_WIDTH_PROFILES.with(|profiles| {
            let mut stack = profiles.borrow_mut();
            let _popped = stack.pop();
            if stack.is_empty() && stack.capacity() > 4 {
                stack.shrink_to_fit();
            }
        });
        if self.has_overrides {
            ACTIVE_OVERRIDE_PROFILE_COUNT.fetch_sub(1, Ordering::Relaxed);
        }
        ACTIVE_WIDTH_PROFILE_COUNT.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(super) fn with_width_profile<T>(profile: &WidthProfile, operation: impl FnOnce() -> T) -> T {
    let has_overrides = profile.per_character_strings || !profile.overrides.is_empty();
    ACTIVE_WIDTH_PROFILE_COUNT.fetch_add(1, Ordering::Relaxed);
    if has_overrides {
        ACTIVE_OVERRIDE_PROFILE_COUNT.fetch_add(1, Ordering::Relaxed);
    }
    ACTIVE_WIDTH_PROFILES.with(|profiles| profiles.borrow_mut().push(profile.clone()));
    let _activation = WidthProfileActivation { has_overrides };
    operation()
}

pub(super) fn with_width_method<T>(method: WidthMethod, operation: impl FnOnce() -> T) -> T {
    if ACTIVE_WIDTH_PROFILE_COUNT.load(Ordering::Relaxed) == 0 && global_width_method() == method {
        return operation();
    }
    let mut profile = WidthProfile::current().unwrap_or_else(|_| WidthProfile::new(method));
    if profile.method == method {
        return operation();
    }
    profile.method = method;
    with_width_profile(&profile, operation)
}

#[inline]
pub(super) fn has_active_width_profile() -> bool {
    if ACTIVE_WIDTH_PROFILE_COUNT.load(Ordering::Relaxed) == 0 {
        return false;
    }
    ACTIVE_WIDTH_PROFILES.with(|profiles| !profiles.borrow().is_empty())
}

/// True when any global character override or an active profile with character
/// overrides is installed. Printable ASCII (`0x20..=0x7E`) always measures 1
/// column when this returns `false`, regardless of active `WidthMethod`.
#[inline]
pub(super) fn has_active_char_overrides() -> bool {
    WIDTH_OVERRIDES_ENABLED.load(Ordering::Acquire)
        || ACTIVE_OVERRIDE_PROFILE_COUNT.load(Ordering::Relaxed) != 0
}

/// True from the first [`set_width_override`] until [`clear_width_overrides`].
#[inline]
pub(super) fn has_width_overrides() -> bool {
    WIDTH_OVERRIDES_ENABLED.load(Ordering::Acquire)
}

#[inline]
fn with_active_width_profile<R>(f: impl FnOnce(&WidthProfile) -> R) -> Option<R> {
    if ACTIVE_WIDTH_PROFILE_COUNT.load(Ordering::Relaxed) == 0 {
        return None;
    }
    ACTIVE_WIDTH_PROFILES.with(|profiles| profiles.borrow().last().map(f))
}

const WIDTH_METHOD_WCWIDTH: u8 = 0;
const WIDTH_METHOD_UNICODE: u8 = 1;
const WIDTH_METHOD_NO_ZWJ: u8 = 2;
const WIDTH_METHOD_UNICODE_WIDE: u8 = 3;

/// U+200D ZERO WIDTH JOINER.
pub const ZWJ: char = '\u{200D}';

static WIDTH_METHOD: AtomicU8 = AtomicU8::new(WIDTH_METHOD_WCWIDTH);
/// Whether the application has chosen a width method through
/// [`set_width_method`]. A renderer then leaves the method alone.
static WIDTH_METHOD_CHOSEN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

static WIDTH_OVERRIDES: OnceLock<RwLock<HashMap<char, usize>>> = OnceLock::new();
static WIDTH_OVERRIDES_ENABLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static WIDTH_STATE: OnceLock<Mutex<()>> = OnceLock::new();
#[cfg(test)]
static WIDTH_STATE_LOCK_ATTEMPTS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

fn lock_width_state() -> MutexGuard<'static, ()> {
    #[cfg(test)]
    WIDTH_STATE_LOCK_ATTEMPTS.fetch_add(1, Ordering::SeqCst);
    WIDTH_STATE
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn width_overrides() -> &'static RwLock<HashMap<char, usize>> {
    WIDTH_OVERRIDES.get_or_init(|| RwLock::new(HashMap::new()))
}

fn read_width_overrides(
    map: &'static RwLock<HashMap<char, usize>>,
) -> RwLockReadGuard<'static, HashMap<char, usize>> {
    map.read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn write_width_overrides(
    map: &'static RwLock<HashMap<char, usize>>,
) -> RwLockWriteGuard<'static, HashMap<char, usize>> {
    map.write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Override the display width for a specific character.
///
/// Any `width` is stored as given. String measurement saturates at
/// `usize::MAX`. `OptimizedBuffer::draw_text`, `draw_text_with_pool`,
/// `draw_char_with_pool` and `TextBufferView::render_to` blank only the
/// columns inside the buffer or viewport for a character wider than the
/// space left, so their work does not grow with the width. A grapheme
/// cell caches at most `GraphemeId::MAX_WIDTH` columns.
pub fn set_width_override(ch: char, width: usize) {
    let _state = lock_width_state();
    {
        let mut map = write_width_overrides(width_overrides());
        map.insert(ch, width);
    }
    WIDTH_OVERRIDES_ENABLED.store(true, Ordering::Release);
}

/// Get a width override for `ch`, if one exists.
#[must_use]
pub fn get_width_override(ch: char) -> Option<usize> {
    if let Some(override_width) = with_active_width_profile(|profile| profile.override_for(ch)) {
        return override_width;
    }
    global_width_override(ch)
}

#[inline]
fn global_width_override(ch: char) -> Option<usize> {
    if !WIDTH_OVERRIDES_ENABLED.load(Ordering::Acquire) {
        return None;
    }

    let map = read_width_overrides(WIDTH_OVERRIDES.get()?);
    map.get(&ch).copied()
}

/// Clear all configured width overrides.
pub fn clear_width_overrides() {
    {
        let _state = lock_width_state();
        if let Some(map) = WIDTH_OVERRIDES.get() {
            write_width_overrides(map).clear();
        }
        WIDTH_OVERRIDES_ENABLED.store(false, Ordering::Release);
    }
    trim_idle_width_caches();
}

/// Reclaim excess heap capacity from idle thread-local and global width caches.
pub fn trim_idle_width_caches() {
    ACTIVE_WIDTH_PROFILES.with(|profiles| {
        let mut stack = profiles.borrow_mut();
        if stack.is_empty() {
            stack.shrink_to_fit();
        }
    });
    if let Some(map) = WIDTH_OVERRIDES.get() {
        let _state = lock_width_state();
        let mut overrides = write_width_overrides(map);
        if overrides.is_empty() {
            overrides.shrink_to_fit();
        }
    }
}

/// Set the global width method used by `display_width` helpers.
///
/// After the first call, renderers no longer apply the width method they
/// detect (see [`RendererOptions::query_capabilities`](crate::renderer::RendererOptions::query_capabilities)).
pub fn set_width_method(method: WidthMethod) {
    let _state = lock_width_state();
    store_width_method(method);
    WIDTH_METHOD_CHOSEN.store(true, Ordering::Relaxed);
}

/// Apply a width method a renderer detected, unless the application has
/// chosen one through [`set_width_method`]. Upstream applies its detected
/// method to every buffer; here an explicit choice wins.
pub fn apply_detected_width_method(method: WidthMethod) {
    let _state = lock_width_state();
    if !WIDTH_METHOD_CHOSEN.load(Ordering::Relaxed) {
        store_width_method(method);
    }
}

fn store_width_method(method: WidthMethod) {
    let value = match method {
        WidthMethod::WcWidth => WIDTH_METHOD_WCWIDTH,
        WidthMethod::Unicode => WIDTH_METHOD_UNICODE,
        WidthMethod::NoZwj => WIDTH_METHOD_NO_ZWJ,
        WidthMethod::UnicodeWide => WIDTH_METHOD_UNICODE_WIDE,
    };
    WIDTH_METHOD.store(value, Ordering::Relaxed);
}

/// Get the global width method.
#[must_use]
pub fn width_method() -> WidthMethod {
    if let Some(method) = with_active_width_profile(|profile| profile.method) {
        return method;
    }
    global_width_method()
}

fn global_width_method() -> WidthMethod {
    match WIDTH_METHOD.load(Ordering::Relaxed) {
        WIDTH_METHOD_UNICODE => WidthMethod::Unicode,
        WIDTH_METHOD_NO_ZWJ => WidthMethod::NoZwj,
        WIDTH_METHOD_UNICODE_WIDE => WidthMethod::UnicodeWide,
        _ => WidthMethod::WcWidth,
    }
}

/// Get the display width of a string in terminal columns (global method).
#[must_use]
pub fn display_width(s: &str) -> usize {
    display_width_with_method(s, width_method())
}

/// Get the display width of a string in terminal columns as a `u32`.
///
/// Buffer coordinates and dimensions are `u32`; this is [`display_width`]
/// clamped to that range so call sites never need a fallible conversion.
/// A width that cannot fit in `u32` saturates to `u32::MAX` rather than
/// wrapping or panicking.
#[must_use]
pub fn text_width(text: &str) -> u32 {
    u32::try_from(display_width(text)).unwrap_or(u32::MAX)
}

/// True for a scalar the terminal would interpret instead of display: the C0
/// range (U+0000..U+001F), DEL (U+007F), and the C1 range (U+0080..U+009F).
///
/// These never belong in a cell. An ESC or a C1 introducer stored as content
/// and written verbatim lets untrusted text assemble a CSI, OSC or DCS
/// sequence out of adjacent cells. Drawing drops them; the writer replaces any
/// that reach it with a space.
#[must_use]
pub fn is_terminal_control(c: char) -> bool {
    c.is_control()
}

/// Get the display width of a character in terminal columns (global method).
///
/// This includes a fast path for ASCII printable characters (0x20-0x7E)
/// which are always width 1 and are the most common case.
#[inline]
#[must_use]
pub fn display_width_char(c: char) -> usize {
    if let Some(width) = with_active_width_profile(|profile| profile.direct_char_width(c)) {
        return width;
    }
    // An override must win before the fast paths below, or a character with
    // an active override (even an ASCII one) would report its unoverridden
    // width here while `display_width` reports the overridden one.
    if let Some(width) = global_width_override(c) {
        return width;
    }
    // Fast path: ASCII printable characters are always width 1
    // This covers the vast majority of terminal content
    if c.is_ascii() && (' '..='~').contains(&c) {
        return 1;
    }
    // Control characters (below space) have width 0
    if c < ' ' {
        return 0;
    }
    char_width_without_overrides(c, global_width_method())
}

/// Cells of the caret or hex notation an editor shows for control `ch`, or 0
/// when `ch` has none. C0 controls and DEL show as `^@`..`^_` and `^?` in two
/// cells, and C1 controls as lowercase hex `<80>`..`<9f>` in four. Tab, line
/// feed and carriage return have no notation. Upstream `controlNotationWidth`
/// (anomalyco/opentui 542275a3, `packages/native/src/utf8.zig`).
#[must_use]
pub fn control_notation_width(ch: char) -> usize {
    match ch {
        '\t' | '\n' | '\r' => 0,
        '\u{0}'..='\u{1f}' | '\u{7f}' => 2,
        '\u{80}'..='\u{9f}' => 4,
        _ => 0,
    }
}

/// Printable ASCII glyph of notation cell `index` for control `ch`. Upstream
/// `controlNotationGlyph` (542275a3). Call only with `index` below
/// [`control_notation_width`]; other inputs return a space.
#[must_use]
pub fn control_notation_glyph(ch: char, index: usize) -> char {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    if index >= control_notation_width(ch) {
        return ' ';
    }
    let cp = u32::from(ch);
    let digit = |n: u32| char::from(DIGITS[(n & 0xf) as usize]);
    match index {
        0 if cp < 0x80 => '^',
        0 => '<',
        // DEL is 0x7f and shows as `^?` (0x3f).
        1 if cp < 0x80 => char::from_u32(cp ^ 0x40).unwrap_or(' '),
        1 => digit(cp >> 4),
        2 => digit(cp),
        _ => '>',
    }
}

/// Get the display width of a string in terminal columns using a specific method.
#[must_use]
pub fn display_width_with_method(s: &str, method: WidthMethod) -> usize {
    if let Some(width) = with_active_width_profile(|profile| profile.string_width(s)) {
        return width;
    }
    if WIDTH_OVERRIDES_ENABLED.load(Ordering::Acquire) {
        // `set_width_override` accepts any `usize`, so the sum saturates at
        // `usize::MAX` instead of overflowing.
        return s
            .chars()
            .map(|ch| display_width_char_with_method(ch, method))
            .fold(0_usize, usize::saturating_add);
    }

    string_width_without_overrides(s, method)
}

/// Sum the widths of `value`'s grapheme clusters, as upstream does and as the
/// buffer draws them, one cluster at a time.
fn string_width_without_overrides(value: &str, method: WidthMethod) -> usize {
    if value.is_ascii() {
        if value.as_bytes().iter().all(|&b| (0x20..=0x7E).contains(&b)) {
            return value.len();
        }
        return method_string_width(value, method);
    }

    let mut characters = value.chars();
    if characters.next().is_some() && characters.next().is_none() {
        return method_string_width(value, method);
    }

    crate::unicode::grapheme::grapheme_indices_with_method(value, method)
        .map(|(_, cluster)| grapheme_cluster_width(cluster, method))
        .sum()
}

fn method_string_width(value: &str, method: WidthMethod) -> usize {
    let mut characters = value.chars();
    if let (Some(only), None) = (characters.next(), characters.next())
        && takes_one_cell_in_every_mode(only)
    {
        return 1;
    }
    match method {
        WidthMethod::WcWidth | WidthMethod::UnicodeWide => UnicodeWidthStr::width(value),
        WidthMethod::Unicode => UnicodeWidthStr::width_cjk(value),
        WidthMethod::NoZwj => UnicodeWidthStr::width(value),
    }
}

/// Measure one cluster with upstream's grapheme rule (`GraphemeWidthState` in
/// `packages/native/src/utf8.zig`), keeping this method's ambiguous width.
///
/// Upstream sets its virama flag only on General_Category=Mn. Setting it on
/// any mark is equivalent: a Devanagari consonant joins a cluster only after a
/// virama (GB9c), and a virama is Mn. U+0E33 and U+0EB3 are the only
/// Grapheme_Cluster_Break=SpacingMark code points that are not Mc, and marks
/// measure 0 here, so upstream's spacing-mark rule reaches only those two.
fn grapheme_cluster_width(cluster: &str, method: WidthMethod) -> usize {
    let mut characters = cluster.chars();
    let Some(first) = characters.next() else {
        return 0;
    };
    if characters.clone().next().is_none() {
        return method_string_width(cluster, method);
    }

    // Upstream gives every Prepend character width 1; unicode-width gives
    // some, such as U+0600, width 0. Only the wide rule can tell the
    // difference, so only it corrects them.
    let codepoint_width = |character| {
        if is_combining_mark(character) {
            0
        } else if method == WidthMethod::UnicodeWide
            && in_ranges(character, &GCB_PREPEND)
            && char_width_without_overrides(character, method) == 0
        {
            1
        } else {
            char_width_without_overrides(character, method)
        }
    };
    let mut width = codepoint_width(first);
    let mut has_width = width > 0;
    let regional_indicator_start = is_regional_indicator(first);
    let emoji_modifier_base_start = is_emoji_modifier_base(first);
    let mut after_mark = false;

    for character in characters {
        if character == '\u{FE0F}' {
            if has_width && width == 1 {
                width = 2;
            }
            continue;
        }
        if is_combining_mark(character) && (method != WidthMethod::UnicodeWide || !is_mc(character))
        {
            after_mark = true;
            continue;
        }

        let character_width = codepoint_width(character);
        if regional_indicator_start && is_regional_indicator(character) {
            width += character_width;
            has_width = true;
        } else if !has_width && character_width > 0 {
            width = character_width;
            has_width = true;
        } else if emoji_modifier_base_start
            && method != WidthMethod::UnicodeWide
            && is_emoji_modifier(character)
        {
            // Upstream draws an emoji modifier sequence in two cells, even on
            // a text-default base; UnicodeWide keeps it at the base's width.
            width = 2;
        } else if has_width
            && ((method == WidthMethod::UnicodeWide && !zero_in_grapheme(character))
                || (matches!(character, '\u{0E33}' | '\u{0EB3}') && character_width > 0))
        {
            // Upstream's unicode-wide branch, then its spacing-mark branch.
            width = width.max(2);
        } else if has_width
            && after_mark
            && is_devanagari_consonant(character)
            && character_width > 0
        {
            if character != '\u{0930}' {
                width += character_width;
            }
            after_mark = false;
        }
    }

    width
}

mod tables;
use tables::{
    GCB_PREPEND, GCB_T, GCB_V, in_ranges, is_devanagari_consonant, is_emoji_modifier,
    is_emoji_modifier_base, is_mc, is_regional_indicator,
};

fn zero_in_grapheme(character: char) -> bool {
    let mc = is_mc(character);
    (!mc && (is_combining_mark(character)
        || char_width_without_overrides(character, WidthMethod::WcWidth) == 0))
        || matches!(character, '\u{1F3FB}'..='\u{1F3FF}')
        || in_ranges(character, &GCB_V)
        || in_ranges(character, &GCB_T)
        || in_ranges(character, &GCB_PREPEND)
}

/// Get the display width of a character in terminal columns using a specific method.
#[must_use]
pub fn display_width_char_with_method(c: char, method: WidthMethod) -> usize {
    if let Some(width) = with_active_width_profile(|profile| profile.method_char_width(c)) {
        return width;
    }
    if let Some(width) = global_width_override(c) {
        return width;
    }

    char_width_without_overrides(c, method)
}

/// Code points that take one cell in every width mode, matching upstream
/// (`packages/native/src/utf8.zig`): soft hyphen `U+00AD`, Hangul filler
/// `U+1160` (`781402a7`), and Unicode 17 `U+1F6D9` (`f7ae3316`).
const fn takes_one_cell_in_every_mode(c: char) -> bool {
    matches!(c, '\u{00AD}' | '\u{1160}' | '\u{1F6D9}')
}

fn char_width_without_overrides(c: char, method: WidthMethod) -> usize {
    if takes_one_cell_in_every_mode(c) {
        return 1;
    }
    match method {
        // A single character cannot form a ZWJ sequence, so `NoZwj` can only
        // differ from `WcWidth` on strings, never on one character.
        WidthMethod::WcWidth | WidthMethod::NoZwj | WidthMethod::UnicodeWide => {
            UnicodeWidthChar::width(c).unwrap_or(0)
        }
        WidthMethod::Unicode => UnicodeWidthChar::width_cjk(c).unwrap_or(0),
    }
}

/// Check if a character is a zero-width character (global method).
#[must_use]
pub fn is_zero_width(c: char) -> bool {
    display_width_char(c) == 0
}

/// Check if a character is wide (takes 2 columns, global method).
#[must_use]
pub fn is_wide(c: char) -> bool {
    display_width_char(c) == 2
}

#[cfg(test)]
mod tests;
