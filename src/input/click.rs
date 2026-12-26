//! Multi-click (double and triple click) detection.
//!
//! No terminal mouse protocol reports a double or triple click: SGR, X11, and
//! urxvt encodings all report individual button presses. A click count has to
//! be derived from the press stream by asking whether the previous press was
//! recent enough and close enough to belong to the same gesture.
//!
//! [`ClickTracker`] holds that state. It is deliberately separate from
//! [`InputParser`](crate::input::InputParser): the parser decodes bytes and has
//! no clock, while click counting is time-based policy the consumer may want to
//! own, reset, or configure per widget.
//!
//! Timing uses [`Instant`], which is monotonic. Wall-clock time can jump
//! backwards across an NTP step or a manual clock change, which turns the
//! "elapsed since the last press" test into a negative interval and either
//! swallows a legitimate double click or escalates two clicks minutes apart.

use crate::terminal::{MouseButton, MouseEvent};
use std::time::{Duration, Instant};

/// Longest gap between two presses that still counts as one multi-click.
///
/// 500 ms matches the upstream implementation (anomalyco/opentui PR #1229) and
/// is the top of the 200-500 ms range desktop toolkits use. The upper end is
/// the right default for a terminal: the press stream arrives over a pty and
/// through a terminal emulator, so it carries more jitter than a local window
/// system's event queue.
pub const MULTI_CLICK_INTERVAL: Duration = Duration::from_millis(500);

/// Largest distance, in cells, between two presses that still counts as one
/// multi-click.
///
/// One cell in each axis. Zero (upstream requires identical coordinates) is too
/// strict here for one concrete reason: a wide (CJK) grapheme covers two
/// columns, so a user aiming at the same character can legitimately report two
/// different columns. One cell absorbs that and ordinary mouse slip; two cells
/// apart is a different character, so it starts a new gesture.
pub const MULTI_CLICK_DISTANCE: u32 = 1;

/// Highest click count reported. A fourth press starts a new sequence at 1.
pub const MAX_CLICK_COUNT: u8 = 3;

/// The press a click count was last derived from.
#[derive(Clone, Copy, Debug)]
struct LastPress {
    x: u32,
    y: u32,
    button: MouseButton,
    at: Instant,
    count: u8,
}

/// Derives double and triple clicks from a stream of mouse presses.
///
/// Feed every mouse event to [`ClickTracker::observe`]; it returns the click
/// count (1, 2, or 3) for presses and `None` for everything else. Releases and
/// moves are ignored rather than treated as a reset, so a press-release-press
/// double click still escalates and a drag between presses does not break it.
///
/// # Examples
///
/// ```
/// use cellblit::input::ClickTracker;
/// use cellblit::{MouseEvent, terminal::MouseButton};
/// use std::time::{Duration, Instant};
///
/// let mut tracker = ClickTracker::new();
/// let press = MouseEvent::press(4, 2, MouseButton::Left);
/// let t0 = Instant::now();
///
/// assert_eq!(tracker.observe(&press, t0), Some(1));
/// assert_eq!(tracker.observe(&press, t0 + Duration::from_millis(80)), Some(2));
/// assert_eq!(tracker.observe(&press, t0 + Duration::from_millis(160)), Some(3));
/// ```
#[derive(Clone, Debug)]
pub struct ClickTracker {
    interval: Duration,
    distance: u32,
    last: Option<LastPress>,
}

impl ClickTracker {
    /// Create a tracker with the default thresholds.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            interval: MULTI_CLICK_INTERVAL,
            distance: MULTI_CLICK_DISTANCE,
            last: None,
        }
    }

    /// Create a tracker with explicit thresholds.
    ///
    /// `interval` is the longest gap between presses that still escalates the
    /// count; `distance` is the largest per-axis movement, in cells, that still
    /// escalates it.
    #[must_use]
    pub const fn with_thresholds(interval: Duration, distance: u32) -> Self {
        Self {
            interval,
            distance,
            last: None,
        }
    }

    /// The time threshold in use.
    #[must_use]
    pub const fn interval(&self) -> Duration {
        self.interval
    }

    /// The position threshold in use, in cells.
    #[must_use]
    pub const fn distance(&self) -> u32 {
        self.distance
    }

    /// The count reported for the most recent press, or 0 before any press.
    #[must_use]
    pub const fn count(&self) -> u8 {
        match self.last {
            Some(last) => last.count,
            None => 0,
        }
    }

    /// Forget the previous press, so the next one counts as a single click.
    ///
    /// Call this when the gesture target changes (focus moves, the view
    /// scrolls under the pointer, a different widget takes the mouse).
    pub const fn reset(&mut self) {
        self.last = None;
    }

    /// Feed a mouse event stamped with the time it was read.
    ///
    /// Returns the click count for a press (1 for a single click, 2 for a
    /// double, 3 for a triple) and `None` for any other kind of event.
    ///
    /// The count escalates only when the press has the same button as the
    /// previous one, arrives within [`ClickTracker::interval`], and lands
    /// within [`ClickTracker::distance`] cells of it. Any other press starts
    /// over at 1, as does the press after a triple click.
    pub fn observe(&mut self, event: &MouseEvent, at: Instant) -> Option<u8> {
        if !event.is_press() {
            return None;
        }

        let count = self.next_count(event, at);
        self.last = Some(LastPress {
            x: event.x,
            y: event.y,
            button: event.button,
            at,
            count,
        });
        Some(count)
    }

    /// Feed a mouse event stamped with the current time.
    ///
    /// Equivalent to [`ClickTracker::observe`] with `Instant::now()`. Prefer
    /// `observe` where the read time is already known, and in tests, where an
    /// injected timestamp is deterministic.
    pub fn observe_now(&mut self, event: &MouseEvent) -> Option<u8> {
        self.observe(event, Instant::now())
    }

    /// The count this press earns, before it is recorded.
    fn next_count(&self, event: &MouseEvent, at: Instant) -> u8 {
        let Some(last) = self.last else {
            return 1;
        };

        if last.count >= MAX_CLICK_COUNT || last.button != event.button {
            return 1;
        }

        // `checked_duration_since` is `None` when `at` precedes the recorded
        // press. That cannot happen with `Instant::now()`, but an injected
        // timestamp can be out of order; treat it as outside the window rather
        // than as a zero-length gap that would escalate.
        let Some(elapsed) = at.checked_duration_since(last.at) else {
            return 1;
        };
        if elapsed > self.interval {
            return 1;
        }

        if last.x.abs_diff(event.x) > self.distance || last.y.abs_diff(event.y) > self.distance {
            return 1;
        }

        last.count + 1
    }
}

impl Default for ClickTracker {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left(x: u32, y: u32) -> MouseEvent {
        MouseEvent::press(x, y, MouseButton::Left)
    }

    fn after(base: Instant, millis: u64) -> Instant {
        base + Duration::from_millis(millis)
    }

    /// A double click is not reported by any terminal; it exists only if two
    /// presses at the same place inside the time window escalate the count.
    #[test]
    fn test_two_presses_in_window_escalate_to_double_click() {
        let mut tracker = ClickTracker::new();
        let t0 = Instant::now();

        assert_eq!(tracker.observe(&left(3, 1), t0), Some(1));
        assert_eq!(tracker.observe(&left(3, 1), after(t0, 100)), Some(2));
    }

    /// Triple click selects a line, so the count has to keep escalating past
    /// two rather than saturating at a double click.
    #[test]
    fn test_three_presses_in_window_escalate_to_triple_click() {
        let mut tracker = ClickTracker::new();
        let t0 = Instant::now();

        tracker.observe(&left(3, 1), t0);
        tracker.observe(&left(3, 1), after(t0, 100));
        assert_eq!(tracker.observe(&left(3, 1), after(t0, 200)), Some(3));
        assert_eq!(tracker.count(), 3);
    }

    /// Reset path one: two presses far enough apart in time are two separate
    /// gestures. Without this, every second click anywhere in a long session
    /// would be read as a double click.
    #[test]
    fn test_press_after_the_interval_resets_to_single_click() {
        let mut tracker = ClickTracker::new();
        let t0 = Instant::now();

        assert_eq!(tracker.observe(&left(3, 1), t0), Some(1));
        let late = after(t0, MULTI_CLICK_INTERVAL.as_millis() as u64 + 1);
        assert_eq!(tracker.observe(&left(3, 1), late), Some(1));
    }

    /// The interval is inclusive: a press exactly at the threshold still
    /// escalates, so the boundary is defined rather than left to rounding.
    #[test]
    fn test_press_exactly_at_the_interval_still_escalates() {
        let mut tracker = ClickTracker::new();
        let t0 = Instant::now();

        tracker.observe(&left(3, 1), t0);
        let edge = t0 + MULTI_CLICK_INTERVAL;
        assert_eq!(tracker.observe(&left(3, 1), edge), Some(2));
    }

    /// Reset path two: a fast press somewhere else is a new gesture. Selecting
    /// one word then quickly clicking another must not select the second word
    /// as if it had been double clicked.
    #[test]
    fn test_press_beyond_the_position_tolerance_resets_to_single_click() {
        let mut tracker = ClickTracker::new();
        let t0 = Instant::now();

        assert_eq!(tracker.observe(&left(3, 1), t0), Some(1));
        assert_eq!(tracker.observe(&left(9, 1), after(t0, 50)), Some(1));

        // The same rule applies vertically.
        let mut tracker = ClickTracker::new();
        tracker.observe(&left(3, 1), t0);
        assert_eq!(tracker.observe(&left(3, 5), after(t0, 50)), Some(1));
    }

    /// A wide (CJK) grapheme covers two columns, so a user clicking the same
    /// character twice can report two different columns. One cell of slack
    /// keeps that a double click.
    #[test]
    fn test_press_one_cell_away_still_escalates() {
        let mut tracker = ClickTracker::new();
        let t0 = Instant::now();

        tracker.observe(&left(4, 2), t0);
        assert_eq!(tracker.observe(&left(5, 2), after(t0, 50)), Some(2));
        assert_eq!(tracker.observe(&left(4, 3), after(t0, 100)), Some(3));
    }

    /// After a triple click there is nothing larger to select, so a fourth
    /// press starts a new sequence instead of running the counter up.
    #[test]
    fn test_fourth_press_starts_a_new_sequence() {
        let mut tracker = ClickTracker::new();
        let t0 = Instant::now();

        tracker.observe(&left(3, 1), t0);
        tracker.observe(&left(3, 1), after(t0, 60));
        tracker.observe(&left(3, 1), after(t0, 120));
        assert_eq!(tracker.observe(&left(3, 1), after(t0, 180)), Some(1));
    }

    /// A right click after a left click is a different gesture, so it must not
    /// inherit the left button's count and open a context menu "on a word".
    #[test]
    fn test_different_button_resets_to_single_click() {
        let mut tracker = ClickTracker::new();
        let t0 = Instant::now();

        tracker.observe(&left(3, 1), t0);
        let right = MouseEvent::press(3, 1, MouseButton::Right);
        assert_eq!(tracker.observe(&right, after(t0, 50)), Some(1));
    }

    /// A real double click is press, release, press, release, and the pointer
    /// often moves a little in between. Non-press events must be transparent,
    /// otherwise no double click would ever be detected.
    #[test]
    fn test_release_and_move_events_do_not_disturb_the_count() {
        let mut tracker = ClickTracker::new();
        let t0 = Instant::now();

        assert_eq!(tracker.observe(&left(3, 1), t0), Some(1));
        assert_eq!(
            tracker.observe(&MouseEvent::release(3, 1, MouseButton::Left), after(t0, 20)),
            None
        );
        assert_eq!(
            tracker.observe(&MouseEvent::move_to(3, 1), after(t0, 30)),
            None
        );
        assert_eq!(tracker.observe(&left(3, 1), after(t0, 60)), Some(2));
    }

    /// Scroll events carry coordinates too; counting them as presses would let
    /// a scroll wheel manufacture a double click.
    #[test]
    fn test_scroll_events_are_not_presses() {
        let mut tracker = ClickTracker::new();
        let t0 = Instant::now();

        assert_eq!(tracker.observe(&MouseEvent::scroll_up(3, 1), t0), None);
        assert_eq!(tracker.count(), 0);
    }

    /// Timestamps only ever move forward with `Instant`, but the injected
    /// timestamp path must not read an out-of-order stamp as a zero-length gap
    /// and escalate on it.
    #[test]
    fn test_backward_timestamp_resets_to_single_click() {
        let mut tracker = ClickTracker::new();
        let t0 = Instant::now();
        let later = after(t0, 200);

        assert_eq!(tracker.observe(&left(3, 1), later), Some(1));
        assert_eq!(tracker.observe(&left(3, 1), t0), Some(1));
    }

    /// A consumer that hands the mouse to another widget needs a way to end
    /// the gesture, or the next click there inherits this one's count.
    #[test]
    fn test_reset_ends_the_gesture() {
        let mut tracker = ClickTracker::new();
        let t0 = Instant::now();

        tracker.observe(&left(3, 1), t0);
        tracker.reset();
        assert_eq!(tracker.count(), 0);
        assert_eq!(tracker.observe(&left(3, 1), after(t0, 50)), Some(1));
    }

    /// The thresholds are policy, so a consumer with a different input device
    /// or test harness must be able to set both.
    #[test]
    fn test_custom_thresholds_are_honored() {
        let mut tracker = ClickTracker::with_thresholds(Duration::from_millis(50), 0);
        let t0 = Instant::now();
        assert_eq!(tracker.interval(), Duration::from_millis(50));
        assert_eq!(tracker.distance(), 0);

        tracker.observe(&left(3, 1), t0);
        assert_eq!(tracker.observe(&left(4, 1), after(t0, 10)), Some(1));

        tracker.observe(&left(3, 1), t0);
        assert_eq!(tracker.observe(&left(3, 1), after(t0, 60)), Some(1));
    }
}
