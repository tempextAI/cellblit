//! Injectable monotonic time sources.
//!
//! Code that reads the time through a [`Clock`], rather than calling
//! [`Instant::now`] itself, lets a test substitute a clock that moves only
//! when told to. [`SystemClock`] reads the platform's monotonic clock;
//! [`ManualClock`] moves only on [`advance`](ManualClock::advance). Some code
//! in this crate still calls [`Instant::now`] directly. Examples are the
//! primitive renderer's split-footer deadline, the terminal-control handshake
//! deadline, and
//! [`ClickTracker::observe_now`](crate::input::ClickTracker::observe_now).
//!
//! The retained renderer reads its clock for frame deltas and for the
//! multi-click window; install one with
//! [`CliRenderer::set_clock`](crate::retained::CliRenderer::set_clock). Code
//! that takes the time as an argument, such as
//! [`ClickTracker::observe`](crate::input::ClickTracker::observe), is given
//! `clock.now()`.
//!
//! Upstream parity: `Clock` and `SystemClock` in `@opentui/core`
//! (`src/lib/clock.ts`), and `ManualClock` (`src/testing/manual-clock.ts`).
//! Upstream reports time as milliseconds in a `number`; this crate reports an
//! [`Instant`], so durations come from [`Instant::duration_since`].
//!
//! Upstream's clock also schedules work through `setTimeout`, `clearTimeout`,
//! `setInterval`, and `clearInterval`, which return the JavaScript-only
//! `TimerHandle`. Those are not part of this contract. Neither the renderer nor
//! the input parser schedules timers: the application's loop decides when to
//! render, and its read timeout decides when held input is released.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A monotonic time source.
///
/// Implementations must never return an earlier [`Instant`] than a previous
/// call on the same clock returned.
pub trait Clock {
    /// The current time.
    fn now(&self) -> Instant;
}

impl<C: Clock + ?Sized> Clock for &C {
    fn now(&self) -> Instant {
        (**self).now()
    }
}

impl<C: Clock + ?Sized> Clock for Box<C> {
    fn now(&self) -> Instant {
        (**self).now()
    }
}

impl<C: Clock + ?Sized> Clock for Rc<C> {
    fn now(&self) -> Instant {
        (**self).now()
    }
}

impl<C: Clock + ?Sized> Clock for Arc<C> {
    fn now(&self) -> Instant {
        (**self).now()
    }
}

/// The platform's monotonic clock, [`Instant::now`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct SystemClock;

impl SystemClock {
    /// The system clock.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// A clock that moves only when told to.
///
/// Clones share one time, so a test keeps a clone after handing one to the
/// renderer and advances both together. It stays on one thread.
#[derive(Clone, Debug)]
pub struct ManualClock {
    origin: Instant,
    elapsed: Rc<Cell<Duration>>,
}

impl ManualClock {
    /// A clock standing at its origin.
    #[must_use]
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
            elapsed: Rc::new(Cell::new(Duration::ZERO)),
        }
    }

    /// Move the clock forward by `by`.
    ///
    /// An advance that would carry the clock past the last [`Instant`] the
    /// platform represents leaves it where it is, so the clock never runs
    /// backward.
    pub fn advance(&self, by: Duration) {
        let next = self.elapsed.get().saturating_add(by);
        if self.origin.checked_add(next).is_some() {
            self.elapsed.set(next);
        }
    }

    /// How far the clock has moved since it was created.
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        self.elapsed.get()
    }
}

impl Default for ManualClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Instant {
        // `advance` keeps `origin + elapsed` representable, so the fallback
        // only stands in for a panic that cannot happen.
        self.origin
            .checked_add(self.elapsed())
            .unwrap_or(self.origin)
    }
}

/// Timers can fire up to about 1 ms before the clock reaches their delay, so
/// every tick window is at least this wide (upstream PR #1803).
const ANIMATION_TIMER_SLACK_MS: f64 = 1.0;

/// Payload delivered to a subscriber registered on [`AnimationClock`] or
/// [`CliRenderer::on_animation_tick`](crate::retained::CliRenderer::on_animation_tick).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimationTick {
    /// Milliseconds elapsed since this subscriber's previous tick (or mount).
    pub elapsed_ms: f64,
    /// Number of aligned due times covered by this frame (always `>= 1`).
    pub ticks: u64,
    /// Frame timestamp in milliseconds on the animation clock.
    pub frame_time_ms: f64,
}

/// Options for subscribing to a shared animation clock (upstream PR #1803).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AnimationTickOptions {
    /// Maximum earliness/lateness window in milliseconds for coalescing with
    /// other subscribers' frames. `None` defaults to half the subscriber's
    /// interval (`500 / fps` ms). Must be `>= 0` and strictly less than
    /// `1000 / fps`.
    pub tolerance_ms: Option<f64>,
}

/// Validation failure returned by [`AnimationClock::subscribe`] and
/// [`CliRenderer::on_animation_tick`](crate::retained::CliRenderer::on_animation_tick).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum AnimationTickError {
    /// `fps` was non-positive, NaN, or infinite.
    InvalidFps(f64),
    /// `tolerance_ms` was negative, NaN, infinite, or `>= 1000 / fps`.
    InvalidTolerance {
        /// The rejected tolerance in milliseconds.
        tolerance_ms: f64,
        /// The subscriber's interval (`1000 / fps`) in milliseconds.
        interval_ms: f64,
    },
    /// `now_ms` was NaN or infinite, or `now_ms * fps` overflowed `f64`.
    InvalidTime(f64),
}

impl std::fmt::Display for AnimationTickError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::InvalidFps(fps) => write!(f, "fps must be positive and finite, got {fps}"),
            Self::InvalidTolerance {
                tolerance_ms,
                interval_ms,
            } => write!(
                f,
                "tolerance must be at least 0 and below the interval ({interval_ms} ms), got {tolerance_ms}"
            ),
            Self::InvalidTime(time_ms) => {
                write!(f, "time_ms must be finite, got {time_ms}")
            }
        }
    }
}

impl std::error::Error for AnimationTickError {}

/// Unique subscription handle returned by [`AnimationClock::subscribe`] and
/// [`CliRenderer::on_animation_tick`](crate::retained::CliRenderer::on_animation_tick).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AnimationTickId(usize);

impl AnimationTickId {
    /// Sentinel handle returned when subscribing on a destroyed renderer.
    pub(crate) const fn noop() -> Self {
        Self(usize::MAX)
    }
}

struct AnimationTicker {
    id: AnimationTickId,
    fps: f64,
    /// Tick window in `ms * fps` units so the default half-interval window is
    /// exact (`500.0`).
    window: f64,
    next: f64,
    last: f64,
    callback: Box<dyn FnMut(AnimationTick)>,
}

/// Shared animation clock that aligns subscriber due times to multiples of
/// `1000 / fps` and coalesces slower subscribers onto faster frames within
/// their tolerance window (GH #29 / upstream PR #1803).
#[derive(Default)]
pub struct AnimationClock {
    tickers: Vec<AnimationTicker>,
    next_id: usize,
}

impl std::fmt::Debug for AnimationClock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnimationClock")
            .field("subscribers", &self.tickers.len())
            .field("next_due_ms", &self.next_due_ms())
            .finish_non_exhaustive()
    }
}

impl AnimationClock {
    /// Create an empty shared animation clock.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            tickers: Vec::new(),
            next_id: 0,
        }
    }

    /// Number of active tick subscribers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tickers.len()
    }

    /// Whether no subscribers are currently registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tickers.is_empty()
    }

    /// Validate `fps` and `options`, returning the subscriber's window in
    /// `ms * fps` units (always `< 1000.0`).
    pub(crate) fn validate_options(
        fps: f64,
        options: AnimationTickOptions,
    ) -> Result<f64, AnimationTickError> {
        let interval_ms = 1000.0 / fps;
        if !(interval_ms > 0.0 && interval_ms.is_finite()) {
            return Err(AnimationTickError::InvalidFps(fps));
        }
        if let Some(tolerance_ms) = options.tolerance_ms
            && !(tolerance_ms >= 0.0 && tolerance_ms < interval_ms)
        {
            return Err(AnimationTickError::InvalidTolerance {
                tolerance_ms,
                interval_ms,
            });
        }
        // Cap timer slack to half an interval so `fps > 1000` cannot push the
        // window to a full interval (`1000.0`).
        let slack = (ANIMATION_TIMER_SLACK_MS * fps).min(500.0);
        let window = options
            .tolerance_ms
            .map_or(500.0, |tolerance| tolerance * fps)
            .max(slack)
            .min(999.999_999);
        Ok(window)
    }

    /// Subscribe `callback` at `fps` ticks per second at current clock time
    /// `now_ms`.
    ///
    /// Due times are aligned to multiples of `1000 / fps`, so equal rates tick
    /// together regardless of when they mount. A newly registered subscriber
    /// never fires on the frame in which it joins.
    pub fn subscribe(
        &mut self,
        fps: f64,
        now_ms: f64,
        callback: impl FnMut(AnimationTick) + 'static,
        options: AnimationTickOptions,
    ) -> Result<AnimationTickId, AnimationTickError> {
        let window = Self::validate_options(fps, options)?;
        if !now_ms.is_finite() || !(now_ms * fps).is_finite() {
            return Err(AnimationTickError::InvalidTime(now_ms));
        }
        let next = ((now_ms * fps + window) / 1000.0).floor() + 1.0;
        let id = AnimationTickId(self.next_id);
        self.next_id = self.next_id.wrapping_add(1);
        if self.next_id == usize::MAX {
            self.next_id = 0;
        }
        self.tickers.push(AnimationTicker {
            id,
            fps,
            window,
            next,
            last: now_ms,
            callback: Box::new(callback),
        });
        Ok(id)
    }

    /// Re-align all active subscribers to a new clock origin `new_now_ms`
    /// (for example after replacing a renderer's clock).
    pub fn rebase(&mut self, new_now_ms: f64) {
        if !new_now_ms.is_finite() {
            return;
        }
        for ticker in &mut self.tickers {
            if (new_now_ms * ticker.fps).is_finite() {
                ticker.last = new_now_ms;
                ticker.next = ((new_now_ms * ticker.fps + ticker.window) / 1000.0).floor() + 1.0;
            }
        }
    }

    /// Remove the subscriber with `id`. Returns `true` if it was present.
    pub fn unsubscribe(&mut self, id: AnimationTickId) -> bool {
        let Some(pos) = self.tickers.iter().position(|t| t.id == id) else {
            return false;
        };
        self.tickers.remove(pos);
        true
    }

    /// Remove all subscribers.
    pub fn clear(&mut self) {
        self.tickers.clear();
    }

    /// Earliest wake timestamp in milliseconds required to satisfy all
    /// subscribers, or `None` when idle.
    ///
    /// Fastest subscribers request frames at their exact due times; slower
    /// subscribers only request a frame at the end of their tolerance window
    /// so they share the faster subscribers' frames.
    #[must_use]
    pub fn next_due_ms(&self) -> Option<f64> {
        if self.tickers.is_empty() {
            return None;
        }
        let fastest = self
            .tickers
            .iter()
            .fold(0.0_f64, |acc, ticker| acc.max(ticker.fps));
        let mut due = f64::INFINITY;
        for ticker in &self.tickers {
            let late = if (ticker.fps - fastest).abs() == 0.0 {
                0.0
            } else {
                ticker.window
            };
            let candidate = (ticker.next * 1000.0 + late) / ticker.fps;
            if candidate < due {
                due = candidate;
            }
        }
        due.is_finite().then_some(due)
    }

    /// Delay from `now_ms` until the next required wake, or `None` when idle
    /// or `now_ms` is non-finite. Saturates at [`Duration::MAX`] for
    /// ultra-slow rates.
    #[must_use]
    pub fn delay_until_next_due(&self, now_ms: f64) -> Option<Duration> {
        if !now_ms.is_finite() {
            return None;
        }
        let due = self.next_due_ms()?;
        let wait_secs = ((due - now_ms) / 1000.0).max(0.0);
        Some(Duration::try_from_secs_f64(wait_secs).unwrap_or(Duration::MAX))
    }

    /// Run every subscriber whose next due time falls within its window at
    /// `frame_time_ms`. Returns the number of subscribers that ticked.
    pub fn run_due(&mut self, frame_time_ms: f64) -> usize {
        if self.tickers.is_empty() || !frame_time_ms.is_finite() {
            return 0;
        }
        let mut fired = 0usize;
        for ticker in &mut self.tickers {
            let scaled = frame_time_ms * ticker.fps + ticker.window;
            if !scaled.is_finite() {
                continue;
            }
            let reach = (scaled / 1000.0).floor();
            if reach < ticker.next {
                continue;
            }
            let count = (reach + 1.0 - ticker.next).max(1.0);
            let ticks = count as u64;
            let elapsed_ms = (frame_time_ms - ticker.last).max(0.0);
            ticker.next = reach + 1.0;
            ticker.last = frame_time_ms;
            (ticker.callback)(AnimationTick {
                elapsed_ms,
                ticks,
                frame_time_ms,
            });
            fired += 1;
        }
        fired
    }
}
