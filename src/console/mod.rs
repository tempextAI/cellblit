//! Bounded log-stream console.
//!
//! [`LogConsole`] is the renderer-first counterpart to a terminal console pane:
//! a ring buffer of [`LogEntry`] lines with a bounded scrollback, a follow-latest
//! pin, per-level styling, and a draw into an [`OptimizedBuffer`]. It owns no
//! input, no event loop and no global state — the caller appends entries, tells
//! it when the user scrolled, and calls [`LogConsole::render`]. Geometry is
//! delegated to [`ScrollView`], so clamping and scrollbar math match every other
//! scrolling surface in the crate.
//!
//! One entry draws as one row; lines are truncated to the viewport width rather
//! than wrapped, so the row count never depends on the width and the scroll
//! offset stays stable across a resize.
//!
//! This is not the Windows [`ConsoleWriter`](crate::terminal::ConsoleWriter), which
//! writes bytes to a real console handle.
//!
//! # Scrollback bound
//!
//! Scrollback is bounded by **entry count first, with a byte cap**. The entry
//! count is the primary bound because it is the one the user experiences: it
//! fixes how far back they can scroll and keeps eviction O(1) per append
//! regardless of line length. The byte cap exists because a count alone does
//! not bound memory — one misbehaving producer emitting megabyte lines would
//! hold the whole flood — so [`LogConsole::new`] applies
//! [`DEFAULT_MAX_BYTES`] and a caller who wants count-only bounding asks for it
//! with [`LogConsole::with_max_bytes(None)`](LogConsole::with_max_bytes). Both
//! bounds evict oldest-first; the byte cap never evicts the last remaining
//! entry, so a single oversized line is still shown rather than silently
//! dropped.

mod entry;

pub use entry::LogEntry;

use std::collections::VecDeque;
use std::ops::Range;

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::event::LogLevel;
use crate::renderer::Rect;
use crate::style::Style;
use crate::surface::ScrollView;
use crate::unicode::display_width;

/// Per-level text styles used when drawing entries.
///
/// Levels are styled, not tagged: the console draws the entry text and nothing
/// else, so a caller that wants a `[WARN]` prefix puts it in the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LevelStyles {
    /// Style for [`LogLevel::Debug`] entries.
    pub debug: Style,
    /// Style for [`LogLevel::Info`] entries.
    pub info: Style,
    /// Style for [`LogLevel::Warn`] entries.
    pub warn: Style,
    /// Style for [`LogLevel::Error`] entries.
    pub error: Style,
}

impl LevelStyles {
    /// The style for `level`.
    #[must_use]
    pub const fn for_level(&self, level: LogLevel) -> Style {
        match level {
            LogLevel::Debug => self.debug,
            LogLevel::Info => self.info,
            LogLevel::Warn => self.warn,
            LogLevel::Error => self.error,
        }
    }

    /// Set the style for `level`.
    pub const fn set(&mut self, level: LogLevel, style: Style) {
        match level {
            LogLevel::Debug => self.debug = style,
            LogLevel::Info => self.info = style,
            LogLevel::Warn => self.warn = style,
            LogLevel::Error => self.error = style,
        }
    }
}

impl Default for LevelStyles {
    /// Muted debug, cyan info, amber warn, red error — legible on a dark
    /// background, which is what a console pane sits on.
    fn default() -> Self {
        Self {
            debug: Style::fg(Rgba::from_rgb_u8(0x6c, 0x6c, 0x8a)),
            info: Style::fg(Rgba::from_rgb_u8(0x4e, 0xcd, 0xc4)),
            warn: Style::fg(Rgba::from_rgb_u8(0xff, 0xe6, 0x6d)),
            error: Style::fg(Rgba::from_rgb_u8(0xff, 0x6b, 0x6b)),
        }
    }
}

/// Default entry cap matching upstream's captured console limit (1,000 writes,
/// GH #47 / upstream PR #1856).
pub const DEFAULT_MAX_ENTRIES: usize = 1_000;

/// Byte cap [`LogConsole::new`] starts with: 8 MiB of stored text.
///
/// The number is chosen from both ends. A console is normally read at a few
/// hundred to a few thousand lines of scrollback, and a log line is normally
/// well under 200 bytes, so 8 MiB is roughly 40,000 ordinary lines — an order
/// of magnitude past any `max_entries` a caller is likely to pass, and the cap
/// therefore never evicts in ordinary use. At the other end it is small enough
/// that the one case the entry count cannot catch — a producer emitting
/// megabyte lines, which captured program output can be — costs megabytes
/// instead of gigabytes. A caller with a real need for more, or for count-only
/// bounding, says so with [`LogConsole::with_max_bytes`].
pub const DEFAULT_MAX_BYTES: usize = 8 * 1024 * 1024;

/// A bounded log stream that draws into an [`OptimizedBuffer`].
///
/// See the module docs for the scrollback bound and the follow/visibility
/// rules. Typical use:
///
#[derive(Clone, Debug)]
pub struct LogConsole {
    entries: VecDeque<LogEntry>,
    max_entries: usize,
    max_bytes: Option<usize>,
    bytes: usize,
    scroll: ScrollView,
    follow: bool,
    visible: bool,
}

impl LogConsole {
    /// Create a console drawn inside `viewport`, keeping at most `max_entries`
    /// lines of scrollback and [`DEFAULT_MAX_BYTES`] of stored text. It starts
    /// pinned to the newest entry and visible.
    ///
    /// `max_entries` of zero is raised to one: a console that can hold nothing
    /// would discard every entry on the way in.
    #[must_use]
    pub fn new(viewport: Rect, max_entries: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            max_entries: max_entries.max(1),
            max_bytes: Some(DEFAULT_MAX_BYTES),
            bytes: 0,
            scroll: ScrollView::new(viewport, 0),
            follow: true,
            visible: true,
        }
    }

    /// Replace the byte cap on stored text (see [`LogEntry::byte_size`]), or
    /// remove it entirely with `None` for a console bounded by entry count
    /// alone. Builder-style; evicts immediately if the console is already over.
    #[must_use]
    pub fn with_max_bytes(mut self, max_bytes: impl Into<Option<usize>>) -> Self {
        self.max_bytes = max_bytes.into();
        let evicted = self.evict_to_bounds();
        self.sync_after_append(evicted);
        self
    }

    /// Start unpinned, so appends never move the viewport until the caller
    /// pins it. Builder-style.
    #[must_use]
    pub const fn with_follow(mut self, follow: bool) -> Self {
        self.follow = follow;
        self
    }

    /// Append `text` at `level`.
    pub fn push(&mut self, level: LogLevel, text: impl Into<String>) {
        self.push_entry(LogEntry::new(level, text));
    }

    /// Append a prepared entry.
    ///
    /// While pinned and visible the viewport follows the new entry. While the
    /// caller has scrolled back, or while the console is hidden, the viewport
    /// does not move — but it does shift with any eviction, so the same lines
    /// stay under the reader's eye.
    pub fn push_entry(&mut self, entry: LogEntry) {
        self.bytes += entry.byte_size();
        self.entries.push_back(entry);
        let evicted = self.evict_to_bounds();
        self.sync_after_append(evicted);
    }

    /// Drop every entry and reset the viewport to the top.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
        self.scroll.set_content_height(0);
        self.scroll.scroll_to_top();
        // An emptied console sits at top == bottom, so it follows again; a
        // prior scroll-back must not leave it unpinned while the live tail
        // streams past invisibly.
        self.refresh_follow();
    }

    /// Take every entry, oldest first, leaving the console empty.
    ///
    /// Arrival order is guaranteed because a caller that captured program
    /// output has to replay it back to the real terminal in the order it
    /// arrived when the console goes away (upstream #293); replaying a captured
    /// log out of order is worse than not capturing it.
    #[must_use]
    pub fn drain(&mut self) -> Vec<LogEntry> {
        let drained: Vec<LogEntry> = self.entries.drain(..).collect();
        self.bytes = 0;
        self.scroll.set_content_height(0);
        self.scroll.scroll_to_top();
        // Same as clear(): an emptied console re-pins so the tail follows again
        //.
        self.refresh_follow();
        drained
    }

    /// Number of stored entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the console holds no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Stored entries, oldest first.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &LogEntry> {
        self.entries.iter()
    }

    /// The entry at `index` counting from the oldest, or `None` past the end.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<&LogEntry> {
        self.entries.get(index)
    }

    /// Scrollback limit in entries.
    #[must_use]
    pub const fn max_entries(&self) -> usize {
        self.max_entries
    }

    /// Scrollback limit in bytes of stored text, when one is set.
    #[must_use]
    pub const fn max_bytes(&self) -> Option<usize> {
        self.max_bytes
    }

    /// Bytes of stored text currently held.
    #[must_use]
    pub const fn total_bytes(&self) -> usize {
        self.bytes
    }

    /// The scroll geometry, for scrollbar thumbs and progress readouts.
    #[must_use]
    pub const fn scroll(&self) -> &ScrollView {
        &self.scroll
    }

    /// The rectangle the console draws into.
    #[must_use]
    pub const fn viewport(&self) -> Rect {
        self.scroll.viewport()
    }

    /// Move or resize the console. The offset is re-clamped, and a pinned
    /// console stays pinned to the newest entry.
    pub fn set_viewport(&mut self, viewport: Rect) {
        self.scroll.set_viewport(viewport);
        if self.follow {
            self.scroll.scroll_to_bottom();
        }
    }

    /// Whether new entries pull the viewport along.
    #[must_use]
    pub const fn is_following(&self) -> bool {
        self.follow
    }

    /// Pin to, or unpin from, the newest entry. Pinning jumps to the bottom.
    pub fn set_follow(&mut self, follow: bool) {
        self.follow = follow;
        if follow && self.visible {
            self.scroll.scroll_to_bottom();
        }
    }

    /// Whether the console is drawn and allowed to auto-scroll.
    #[must_use]
    pub const fn is_visible(&self) -> bool {
        self.visible
    }

    /// Show or hide the console.
    ///
    /// A hidden console draws nothing and stops auto-scrolling: appends still
    /// land in the ring buffer, but the viewport does not move. Upstream fix
    /// 280a3c80 is the reason — a hidden console that keeps auto-scrolling
    /// accumulates scroll state nobody can see, and the pane jumps to a
    /// position the user never chose when it comes back. Showing it again
    /// re-syncs once: pinned means jump to the newest entry, unpinned means
    /// resume where the reader left off.
    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        if visible && self.follow {
            self.scroll.scroll_to_bottom();
        }
    }

    /// Current scroll offset, in entries, of the top visible row.
    #[must_use]
    pub const fn scroll_offset(&self) -> u32 {
        self.scroll.scroll_offset()
    }

    /// Largest valid scroll offset.
    #[must_use]
    pub const fn max_offset(&self) -> u32 {
        self.scroll.max_offset()
    }

    /// Scroll by a signed entry delta, saturating at both ends. Positive
    /// scrolls toward the newest entry.
    pub fn scroll_by(&mut self, delta: i64) {
        self.scroll.scroll_by(delta);
        self.refresh_follow();
    }

    /// Set the scroll offset, clamped to the content.
    pub fn set_offset(&mut self, offset: u32) {
        self.scroll.set_offset(offset);
        self.refresh_follow();
    }

    /// Scroll to the oldest entry. This unpins unless everything fits.
    pub fn scroll_to_top(&mut self) {
        self.scroll.scroll_to_top();
        self.refresh_follow();
    }

    /// Scroll to the newest entry, which re-pins the follow.
    pub fn scroll_to_bottom(&mut self) {
        self.scroll.scroll_to_bottom();
        self.follow = true;
    }

    /// The visible entries paired with the absolute screen row each draws on.
    /// Empty while the console is hidden.
    pub fn visible_entries(&self) -> impl Iterator<Item = (u32, &LogEntry)> {
        let (start, end) = if self.visible {
            self.scroll.visible_range()
        } else {
            (0, 0)
        };
        let top = self.scroll.viewport().y;
        (start..end).filter_map(move |row| {
            let entry = self.entries.get(row as usize)?;
            Some((top + (row - start), entry))
        })
    }

    /// Draw the visible entries into `buffer`, each styled by its level and
    /// truncated to the viewport width. Draws nothing while hidden.
    ///
    /// An entry that carried ANSI escapes is drawn as styled text rather than
    /// as one flat run: the styles its escapes describe are parsed once when the
    /// entry is built (see
    /// [`parse_sgr_spans`](crate::ansi::parse_sgr_spans)), and each span draws
    /// with its own colors and attributes over the level style, so a captured
    /// colored line looks the way it did in the terminal it came from. Anything
    /// the escapes leave unset — most often the color of the text outside any
    /// span — falls back to the level style.
    pub fn render(&self, buffer: &mut OptimizedBuffer, styles: &LevelStyles) {
        let vp = self.scroll.viewport();
        if !self.visible || vp.width == 0 || vp.height == 0 {
            return;
        }
        let width = vp.width as usize;
        for (y, entry) in self.visible_entries() {
            let text = entry.truncated(width);
            if text.is_empty() {
                continue;
            }
            let level = styles.for_level(entry.level());
            if entry.has_ansi() {
                draw_spans(buffer, vp.x, y, text, entry.spans(), level);
            } else {
                buffer.draw_text(vp.x, y, text, level);
            }
        }
    }

    /// Evict oldest entries until both bounds hold. Returns how many went.
    fn evict_to_bounds(&mut self) -> u32 {
        let mut evicted = 0u32;
        while self.entries.len() > self.max_entries || self.over_byte_bound() {
            let Some(entry) = self.entries.pop_front() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(entry.byte_size());
            evicted += 1;
        }
        evicted
    }

    /// Over the byte cap with something to give up — the last entry is kept so
    /// a line larger than the cap is still readable.
    fn over_byte_bound(&self) -> bool {
        self.max_bytes
            .is_some_and(|cap| self.bytes > cap && self.entries.len() > 1)
    }

    /// Re-apply geometry after an append: grow the content, then either follow
    /// the newest entry or hold the reader's position across the eviction.
    fn sync_after_append(&mut self, evicted: u32) {
        let previous_offset = self.scroll.scroll_offset();
        let height = u32::try_from(self.entries.len()).unwrap_or(u32::MAX);
        self.scroll.set_content_height(height);
        if self.follow && self.visible {
            self.scroll.scroll_to_bottom();
        } else if evicted > 0 {
            // Hold the reader's view across the eviction: `evicted` rows left
            // the front, so the same content stays put when the offset drops by
            // exactly that. Base the shift on the pre-resize offset and set it
            // absolutely, so set_content_height's own re-clamp above is not
            // counted a second time. The byte cap, unlike the count cap, can
            // shrink the content and trigger that clamp.
            self.scroll
                .set_offset(previous_offset.saturating_sub(evicted));
        }
    }

    /// A manual scroll that lands on the newest entry re-pins the follow;
    /// anything short of it unpins, so later appends leave the viewport alone.
    fn refresh_follow(&mut self) {
        self.follow = self.scroll.scroll_offset() == self.scroll.max_offset();
    }
}

/// Draw `text` at `(x, y)` with the entry's parsed `spans`.
///
/// `text` is a prefix of the entry's stripped text and the span ranges index
/// that same stripped text, so a span is sliced directly and one that starts
/// past the truncation point ends the row. Spans are in order, so the first
/// span past the truncation point ends the loop and the work done here is
/// bounded by the viewport width rather than by the length of the line. Each
/// span merges over `level`, which therefore supplies whatever the escapes left
/// unset.
fn draw_spans(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    text: &str,
    spans: &[(Range<usize>, Style)],
    level: Style,
) {
    let mut column = 0u32;
    for (range, style) in spans {
        if range.start >= text.len() {
            break;
        }
        let piece = &text[range.start..range.end.min(text.len())];
        if piece.is_empty() {
            continue;
        }
        buffer.draw_text(x + column, y, piece, level.merge(*style));
        column += u32::try_from(display_width(piece)).unwrap_or(u32::MAX);
    }
}

#[cfg(test)]
mod tests;
