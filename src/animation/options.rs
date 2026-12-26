//! Timeline and animation option records, and the typed target contract.
//!
//! These are the Rust forms of upstream `TimelineOptions`, `AnimationOptions`,
//! and `JSAnimation` (`animation/Timeline.ts:3-30`). Upstream animates any
//! numeric property of any object by name. Rust animates typed
//! [`AnimatedProperty`] handles instead: each handle reads and writes one
//! `f64`, and [`AnimationOptions::with_property`] pairs it with its end value.

use std::cell::Cell;
use std::fmt;
use std::rc::Rc;

use super::easing::Easing;

/// Duration that upstream uses when a timeline or animation gives none, in
/// milliseconds.
pub const DEFAULT_DURATION_MS: f64 = 1000.0;

/// A callback with no arguments, as timelines and animations store them.
pub type TimelineCallback = Box<dyn FnMut()>;

/// The per-update callback of an animation.
pub type AnimationUpdateCallback = Box<dyn FnMut(JSAnimation)>;

/// One numeric value that a timeline animates.
///
/// This is the typed form of an upstream animation target property. The
/// timeline reads [`value`](Self::value) once, when the animation first
/// starts, and from then on writes interpolated values through
/// [`set_value`](Self::set_value).
///
/// `Rc<Cell<f64>>` implements this trait, so the usual pattern is to keep one
/// clone of the handle and give the other to the animation. After the
/// following, `x.get()` is 50:
///
/// ```text
/// let x = Rc::new(Cell::new(0.0));
/// let mut timeline = Timeline::new(TimelineOptions::new());
/// timeline.add(AnimationOptions::new(1000.0).with_property(x.clone(), 100.0), 0.0);
/// timeline.play();
/// timeline.update(500.0);
/// ```
///
/// A type with a setter that does more than store the value, such as one that
/// marks a renderable dirty, implements the trait itself. Only
/// `Rc<Cell<f64>>` implements it here. The orphan rule stops another crate
/// from implementing it for a handle type that neither crate owns, such as
/// `Rc<RefCell<f64>>` or `Arc<Mutex<f64>>`, so that crate wraps the handle in
/// a type of its own.
pub trait AnimatedProperty {
    /// The current value.
    fn value(&self) -> f64;

    /// Store a new value.
    fn set_value(&mut self, value: f64);
}

impl AnimatedProperty for Rc<Cell<f64>> {
    fn value(&self) -> f64 {
        self.get()
    }

    fn set_value(&mut self, value: f64) {
        self.set(value);
    }
}

/// What an animation's `on_update` callback receives, as upstream
/// `JSAnimation` carries it.
///
/// Upstream also passes the animated target objects in `targets`. Rust has no
/// target objects: the callback captures clones of the [`AnimatedProperty`]
/// handles it needs to read.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct JSAnimation {
    /// Milliseconds the timeline advanced in this update (upstream
    /// `deltaTime`).
    pub delta_time: f64,
    /// Eased progress through the current cycle, before an alternating cycle
    /// reverses it (upstream `progress`).
    pub progress: f64,
    /// The timeline's time when the update ran, in milliseconds (upstream
    /// `currentTime`).
    pub current_time: f64,
}

impl JSAnimation {
    pub(crate) const fn new(delta_time: f64, progress: f64, current_time: f64) -> Self {
        Self {
            delta_time,
            progress,
            current_time,
        }
    }
}

/// How many times an animation plays, the Rust form of upstream
/// `loop?: boolean | number`.
///
/// Upstream's fractional and negative counts are not supported. A negative
/// count completes the animation as soon as it starts upstream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AnimationLoop {
    /// Play this many times. `Times(0)` plays once, as upstream `loop: 0` does.
    /// Upstream `loop: false` and an absent `loop` are `Times(1)`.
    Times(u32),
    /// Repeat for as long as the timeline runs (upstream `loop: true`).
    Forever,
}

impl Default for AnimationLoop {
    fn default() -> Self {
        Self::Times(1)
    }
}

impl AnimationLoop {
    /// The upstream `maxLoops` value: the number of plays, at least 1, or
    /// infinity for [`Forever`](Self::Forever).
    #[must_use]
    pub fn max_loops(self) -> f64 {
        match self {
            Self::Times(0 | 1) => 1.0,
            Self::Times(count) => f64::from(count),
            Self::Forever => f64::INFINITY,
        }
    }
}

/// One animated value and the value it moves to.
pub struct AnimationProperty {
    pub(crate) target: Box<dyn AnimatedProperty>,
    pub(crate) end_value: f64,
}

/// Options for [`Timeline::new`](super::Timeline::new), as upstream
/// `TimelineOptions` carries them.
///
/// Times are in milliseconds, as upstream.
#[non_exhaustive]
pub struct TimelineOptions {
    /// Length of the timeline in milliseconds (upstream `duration`).
    /// Default 1000. As upstream, a timeline built with 0 or `NaN` uses 1000.
    pub duration: f64,
    /// Whether the timeline starts over when it reaches its end (upstream
    /// `loop`). Default false.
    pub r#loop: bool,
    /// Whether [`TimelineEngine::create_timeline`](super::TimelineEngine::create_timeline)
    /// starts the timeline playing (upstream `autoplay`). Default true.
    /// [`Timeline::new`](super::Timeline::new) never starts playback.
    pub autoplay: bool,
    /// Called each time a non-looping timeline reaches its end (upstream
    /// `onComplete`).
    pub on_complete: Option<TimelineCallback>,
    /// Called on each [`Timeline::pause`](super::Timeline::pause) (upstream
    /// `onPause`).
    pub on_pause: Option<TimelineCallback>,
}

impl Default for TimelineOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for TimelineOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TimelineOptions")
            .field("duration", &self.duration)
            .field("loop", &self.r#loop)
            .field("autoplay", &self.autoplay)
            .field("on_complete", &self.on_complete.is_some())
            .field("on_pause", &self.on_pause.is_some())
            .finish()
    }
}

impl TimelineOptions {
    /// The upstream defaults: 1000 ms, no loop, autoplay, no callbacks.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            duration: DEFAULT_DURATION_MS,
            r#loop: false,
            autoplay: true,
            on_complete: None,
            on_pause: None,
        }
    }

    /// Set the length in milliseconds.
    #[must_use]
    pub const fn with_duration(mut self, duration: f64) -> Self {
        self.duration = duration;
        self
    }

    /// Set whether the timeline loops.
    #[must_use]
    pub const fn with_loop(mut self, looping: bool) -> Self {
        self.r#loop = looping;
        self
    }

    /// Set whether a created timeline starts playing.
    #[must_use]
    pub const fn with_autoplay(mut self, autoplay: bool) -> Self {
        self.autoplay = autoplay;
        self
    }

    /// Set the completion callback.
    #[must_use]
    pub fn with_on_complete(mut self, callback: impl FnMut() + 'static) -> Self {
        self.on_complete = Some(Box::new(callback));
        self
    }

    /// Set the pause callback.
    #[must_use]
    pub fn with_on_pause(mut self, callback: impl FnMut() + 'static) -> Self {
        self.on_pause = Some(Box::new(callback));
        self
    }
}

/// Options for one animation on a timeline, as upstream `AnimationOptions`
/// carries them.
///
/// Upstream puts the animated properties in the same object as the options,
/// through an index signature. Rust keeps them in a typed list that
/// [`with_property`](Self::with_property) fills. Times are in milliseconds.
#[non_exhaustive]
pub struct AnimationOptions {
    /// Length of one play in milliseconds (upstream `duration`). Default 1000.
    pub duration: f64,
    /// Easing curve (upstream `ease`). Default [`Easing::Linear`].
    pub ease: Easing,
    /// Called after each update writes the animated values (upstream
    /// `onUpdate`).
    pub on_update: Option<AnimationUpdateCallback>,
    /// Called once when the last play ends (upstream `onComplete`).
    pub on_complete: Option<TimelineCallback>,
    /// Called once when the animation first starts (upstream `onStart`).
    pub on_start: Option<TimelineCallback>,
    /// Called when a play other than the last one ends (upstream `onLoop`).
    pub on_loop: Option<TimelineCallback>,
    /// How many times the animation plays (upstream `loop`).
    pub r#loop: AnimationLoop,
    /// Pause in milliseconds after each play before the next one starts
    /// (upstream `loopDelay`). Default 0.
    pub loop_delay: f64,
    /// Whether every second play runs backwards (upstream `alternate`).
    pub alternate: bool,
    /// Whether the timeline removes the animation once it completes (upstream
    /// `once`).
    pub once: bool,
    pub(crate) properties: Vec<AnimationProperty>,
}

impl Default for AnimationOptions {
    fn default() -> Self {
        Self::new(DEFAULT_DURATION_MS)
    }
}

impl fmt::Debug for AnimationOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let end_values: Vec<f64> = self.properties.iter().map(|p| p.end_value).collect();
        f.debug_struct("AnimationOptions")
            .field("duration", &self.duration)
            .field("ease", &self.ease)
            .field("on_update", &self.on_update.is_some())
            .field("on_complete", &self.on_complete.is_some())
            .field("on_start", &self.on_start.is_some())
            .field("on_loop", &self.on_loop.is_some())
            .field("loop", &self.r#loop)
            .field("loop_delay", &self.loop_delay)
            .field("alternate", &self.alternate)
            .field("once", &self.once)
            .field("end_values", &end_values)
            .finish()
    }
}

impl AnimationOptions {
    /// An animation of `duration` milliseconds with no properties, linear
    /// easing, one play, and no callbacks.
    #[must_use]
    pub const fn new(duration: f64) -> Self {
        Self {
            duration,
            ease: Easing::Linear,
            on_update: None,
            on_complete: None,
            on_start: None,
            on_loop: None,
            r#loop: AnimationLoop::Times(1),
            loop_delay: 0.0,
            alternate: false,
            once: false,
            properties: Vec::new(),
        }
    }

    /// Animate `target` from its value at the start of the animation to
    /// `end_value`.
    ///
    /// The timeline writes the properties in the order they were added.
    #[must_use]
    pub fn with_property(
        mut self,
        target: impl AnimatedProperty + 'static,
        end_value: f64,
    ) -> Self {
        self.properties.push(AnimationProperty {
            target: Box::new(target),
            end_value,
        });
        self
    }

    /// The number of animated properties.
    #[must_use]
    pub fn property_count(&self) -> usize {
        self.properties.len()
    }

    /// Set the length of one play in milliseconds.
    #[must_use]
    pub const fn with_duration(mut self, duration: f64) -> Self {
        self.duration = duration;
        self
    }

    /// Set the easing curve.
    #[must_use]
    pub const fn with_ease(mut self, ease: Easing) -> Self {
        self.ease = ease;
        self
    }

    /// Set the per-update callback.
    #[must_use]
    pub fn with_on_update(mut self, callback: impl FnMut(JSAnimation) + 'static) -> Self {
        self.on_update = Some(Box::new(callback));
        self
    }

    /// Set the completion callback.
    #[must_use]
    pub fn with_on_complete(mut self, callback: impl FnMut() + 'static) -> Self {
        self.on_complete = Some(Box::new(callback));
        self
    }

    /// Set the start callback.
    #[must_use]
    pub fn with_on_start(mut self, callback: impl FnMut() + 'static) -> Self {
        self.on_start = Some(Box::new(callback));
        self
    }

    /// Set the loop callback.
    #[must_use]
    pub fn with_on_loop(mut self, callback: impl FnMut() + 'static) -> Self {
        self.on_loop = Some(Box::new(callback));
        self
    }

    /// Set how many times the animation plays.
    #[must_use]
    pub const fn with_loop(mut self, looping: AnimationLoop) -> Self {
        self.r#loop = looping;
        self
    }

    /// Set the pause between plays in milliseconds.
    #[must_use]
    pub const fn with_loop_delay(mut self, loop_delay: f64) -> Self {
        self.loop_delay = loop_delay;
        self
    }

    /// Set whether every second play runs backwards.
    #[must_use]
    pub const fn with_alternate(mut self, alternate: bool) -> Self {
        self.alternate = alternate;
        self
    }

    /// Set whether the timeline removes the animation once it completes.
    #[must_use]
    pub const fn with_once(mut self, once: bool) -> Self {
        self.once = once;
        self
    }
}
