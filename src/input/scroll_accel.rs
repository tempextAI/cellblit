//! Mouse-wheel acceleration policies.
//!
//! A terminal reports each wheel notch as a separate scroll event with a fixed
//! delta. An acceleration policy turns the timing of those events into a
//! multiplier for the delta, so a quick burst of notches covers more rows than
//! the same notches spread out over time.
//!
//! This module is the counterpart of upstream `lib/scroll-acceleration.ts`
//! (`anomalyco/opentui` `packages/core`):
//!
//! | Upstream export | Rust contract |
//! | --- | --- |
//! | `ScrollAcceleration` (`:1-4`) | [`ScrollAcceleration`] trait |
//! | `LinearScrollAccel` (`:6-12`) | [`LinearScrollAccel`] |
//! | `MacOSScrollAccel` (`:34-98`) | [`MacOSScrollAccel`], options in [`MacOSScrollAccelOptions`] |
//!
//! # Applying the multiplier
//!
//! The policy only computes the multiplier. The consumer calls
//! [`ScrollAcceleration::tick`] once per wheel event, multiplies the event's
//! delta by the result, and applies the scroll direction itself. This is the
//! upstream `ScrollBox` order: it ticks before it looks at the direction.
//!
//! # Direction
//!
//! The multiplier does not depend on the direction. Events up, down, left, and
//! right all count toward one streak, and a reversal does not reset it. This
//! matches upstream, where `MacOSScrollAccel` never sees the direction.
//!
//! # Reset
//!
//! [`ScrollAcceleration::reset`] forgets the streak, so the next tick returns
//! 1 and starts a new one. Upstream `ScrollBox` calls it when a scrollbar key
//! moves the view; a consumer that scrolls by other means should do the same.
//!
//! # Time input
//!
//! `tick` takes the event time as an [`Instant`] argument and reads no clock
//! itself. A consumer passes `Instant::now()`, the reading of an injected
//! clock, or a fixed sequence of instants to replay recorded input.
//!
//! # Compatibility boundary
//!
//! - Upstream `tick(now?)` defaults `now` to `Date.now()`. In Rust the argument
//!   is required, so the policy never reads a clock itself and every caller
//!   chooses the time source.
//! - Upstream times are millisecond numbers, and a stored time of 0 means "no
//!   previous tick". Rust uses [`Instant`] and `Option`, so no instant is
//!   reserved. Instants earlier than the previous tick give a zero interval,
//!   which is ignored like any interval below 6 ms; upstream gets the same
//!   result from a negative interval.
//! - Upstream subtracts absolute millisecond timestamps, so an interval with a
//!   fractional part carries the rounding error of the timestamp's magnitude.
//!   Rust intervals are exact to the nanosecond. For whole-millisecond
//!   intervals, which is what upstream gets from `Date.now()`, the multipliers
//!   are bit-identical; for fractional ones they differ in about the twelfth
//!   significant digit.
//! - Upstream keeps a reference to the caller's options object and reads it on
//!   every tick. Rust copies [`MacOSScrollAccelOptions`] at construction; to
//!   change the curve, build a new policy.

use std::fmt;
use std::time::{Duration, Instant};

/// A mouse-wheel acceleration policy.
///
/// Upstream `ScrollAcceleration`. The trait is object safe, so a scroll
/// container can hold any policy as `Box<dyn ScrollAcceleration>`. It requires
/// [`fmt::Debug`] so such a container can still derive `Debug`, as retained
/// renderables do.
pub trait ScrollAcceleration: fmt::Debug {
    /// Record one wheel event received at `now` and return the multiplier for
    /// its delta.
    ///
    /// The result is 1 for an unaccelerated event and is never below 1 for the
    /// policies in this module with their default options.
    fn tick(&mut self, now: Instant) -> f64;

    /// Forget the current streak so the next tick starts a new one.
    fn reset(&mut self);
}

/// Constant acceleration: every wheel event scrolls by its own delta.
///
/// Upstream `LinearScrollAccel`. [`tick`](ScrollAcceleration::tick) always
/// returns 1 and [`reset`](ScrollAcceleration::reset) does nothing. This is the
/// policy upstream `ScrollBox` uses when the application sets none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LinearScrollAccel;

impl LinearScrollAccel {
    /// Create the linear policy.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl ScrollAcceleration for LinearScrollAccel {
    fn tick(&mut self, _now: Instant) -> f64 {
        1.0
    }

    fn reset(&mut self) {}
}

/// Default for [`MacOSScrollAccelOptions::a`].
const DEFAULT_A: f64 = 0.8;
/// Default for [`MacOSScrollAccelOptions::tau`].
const DEFAULT_TAU: f64 = 3.0;
/// Default for [`MacOSScrollAccelOptions::max_multiplier`].
const DEFAULT_MAX_MULTIPLIER: f64 = 6.0;

/// Curve parameters for [`MacOSScrollAccel`].
///
/// Upstream passes these as the optional constructor object
/// `{ A?, tau?, maxMultiplier? }`. Each field here holds the default upstream
/// substitutes for an omitted key. Upstream validates none of them, and
/// neither does Rust: a value that makes the curve NaN gives a NaN multiplier
/// in both.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct MacOSScrollAccelOptions {
    /// Gain of the curve, upstream `A`. Default 0.8. Larger values accelerate
    /// harder at every speed.
    pub a: f64,
    /// Time constant of the curve, upstream `tau`. Default 3. Larger values
    /// need a faster streak for the same multiplier.
    pub tau: f64,
    /// Highest multiplier returned, upstream `maxMultiplier`. Default 6.
    pub max_multiplier: f64,
}

impl MacOSScrollAccelOptions {
    /// Options with every upstream default.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            a: DEFAULT_A,
            tau: DEFAULT_TAU,
            max_multiplier: DEFAULT_MAX_MULTIPLIER,
        }
    }

    /// Set the gain, upstream `A`.
    #[must_use]
    pub const fn with_a(mut self, a: f64) -> Self {
        self.a = a;
        self
    }

    /// Set the time constant, upstream `tau`.
    #[must_use]
    pub const fn with_tau(mut self, tau: f64) -> Self {
        self.tau = tau;
        self
    }

    /// Set the highest multiplier, upstream `maxMultiplier`.
    #[must_use]
    pub const fn with_max_multiplier(mut self, max_multiplier: f64) -> Self {
        self.max_multiplier = max_multiplier;
        self
    }
}

impl Default for MacOSScrollAccelOptions {
    fn default() -> Self {
        Self::new()
    }
}

/// Number of recent intervals averaged, upstream `historySize`.
const HISTORY_SIZE: usize = 3;
/// A gap longer than this ends the streak, upstream `streakTimeout`.
const STREAK_TIMEOUT: Duration = Duration::from_millis(150);
/// A gap shorter than this belongs to the previous event, upstream
/// `minTickInterval`.
const MIN_TICK_INTERVAL: Duration = Duration::from_millis(6);
/// The average interval, in milliseconds, that counts as velocity 1.
const REFERENCE_INTERVAL_MS: f64 = 100.0;

/// Wheel acceleration modelled on macOS: fast streaks scroll further.
///
/// Upstream `MacOSScrollAccel`. Each tick measures the interval since the
/// previous counted tick:
///
/// - The first tick, and any tick more than 150 ms after the previous counted
///   tick, starts a new streak and returns 1.
/// - A tick less than 6 ms after the previous counted tick returns 1 and is not
///   counted. Some terminals, Ghostty among them, send two or more events about
///   4 ms apart for one wheel notch; counting them would accelerate a slow
///   scroll.
/// - Any other tick is counted. The policy averages the last three counted
///   intervals in milliseconds, takes `velocity = 100 / average`, and returns
///   `min(1 + a * (exp(velocity / tau) - 1), max_multiplier)`.
///
/// With the default options, a steady streak at 100 ms per notch returns about
/// 1.32, at 50 ms about 1.76, at 20 ms about 4.44, and from 6 to 16 ms the cap
/// of 6. Below 6 ms some ticks are ignored and return 1: a 5 ms streak
/// alternates between 1 and 6.
#[derive(Clone, Debug)]
pub struct MacOSScrollAccel {
    options: MacOSScrollAccelOptions,
    /// Time of the last counted tick, or `None` before the first tick and after
    /// a reset.
    last_tick: Option<Instant>,
    /// The latest counted intervals in milliseconds, oldest first. Only the
    /// first `history_len` entries are meaningful.
    history: [f64; HISTORY_SIZE],
    history_len: usize,
}

impl MacOSScrollAccel {
    /// Create the policy with the upstream default options.
    #[must_use]
    pub const fn new() -> Self {
        Self::with_options(MacOSScrollAccelOptions::new())
    }

    /// Create the policy with explicit options, like upstream
    /// `new MacOSScrollAccel(opts)`.
    #[must_use]
    pub const fn with_options(options: MacOSScrollAccelOptions) -> Self {
        Self {
            options,
            last_tick: None,
            history: [0.0; HISTORY_SIZE],
            history_len: 0,
        }
    }

    /// Start a new streak at `now` with an empty interval history.
    fn start_streak(&mut self, now: Option<Instant>) {
        self.last_tick = now;
        self.history = [0.0; HISTORY_SIZE];
        self.history_len = 0;
    }

    /// Append one interval, dropping the oldest when the history is full.
    fn push_interval(&mut self, millis: f64) {
        if let Some(slot) = self.history.get_mut(self.history_len) {
            *slot = millis;
            self.history_len += 1;
        } else {
            self.history.rotate_left(1);
            if let Some(slot) = self.history.last_mut() {
                *slot = millis;
            }
        }
    }
}

impl Default for MacOSScrollAccel {
    fn default() -> Self {
        Self::new()
    }
}

impl ScrollAcceleration for MacOSScrollAccel {
    fn tick(&mut self, now: Instant) -> f64 {
        let Some(last) = self.last_tick else {
            self.start_streak(Some(now));
            return 1.0;
        };
        let interval = now.saturating_duration_since(last);
        if interval > STREAK_TIMEOUT {
            self.start_streak(Some(now));
            return 1.0;
        }
        if interval < MIN_TICK_INTERVAL {
            return 1.0;
        }

        self.last_tick = Some(now);
        self.push_interval(duration_millis(interval));

        // Sum oldest first, as upstream's `reduce` does, so the float result
        // matches.
        let (sum, count) = self
            .history
            .iter()
            .take(self.history_len)
            .fold((0.0_f64, 0.0_f64), |(sum, count), millis| {
                (sum + millis, count + 1.0)
            });
        let average = sum / count;
        let velocity = REFERENCE_INTERVAL_MS / average;
        let x = velocity / self.options.tau;
        #[expect(
            clippy::imprecise_flops,
            reason = "upstream computes Math.exp(x) - 1; exp_m1 would round differently"
        )]
        let multiplier = 1.0 + self.options.a * (x.exp() - 1.0);
        js_min(multiplier, self.options.max_multiplier)
    }

    fn reset(&mut self) {
        self.start_streak(None);
    }
}

/// `duration` in milliseconds.
///
/// The whole-second part and the nanosecond part convert separately, so a
/// whole number of milliseconds converts exactly, as upstream's millisecond
/// numbers do.
fn duration_millis(duration: Duration) -> f64 {
    duration.as_secs() as f64 * 1000.0 + f64::from(duration.subsec_nanos()) / 1_000_000.0
}

/// JavaScript `Math.min(value, cap)`.
///
/// Unlike [`f64::min`], a NaN operand gives NaN rather than the other operand.
fn js_min(value: f64, cap: f64) -> f64 {
    if value.is_nan() || cap.is_nan() {
        f64::NAN
    } else {
        value.min(cap)
    }
}
