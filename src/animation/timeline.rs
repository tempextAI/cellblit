//! The timeline: its own clock, and the animations, callbacks, and synced
//! timelines placed on it.
//!
//! This is the Rust form of upstream `Timeline` (`animation/Timeline.ts:113-498`).
//! The evaluation follows upstream step for step, including the order of
//! callbacks and the points where values are written.

use std::fmt;

use super::easing::Easing;
use super::options::{
    AnimationOptions, AnimationProperty, AnimationUpdateCallback, DEFAULT_DURATION_MS, JSAnimation,
    TimelineCallback, TimelineOptions,
};

/// Upstream wraps a looping timeline and then calls `update` once more with
/// the time left over. The leftover is less than the duration, so the second
/// pass cannot wrap again. For a positive duration, two passes are therefore
/// exactly what upstream runs; the bound only matters for a negative
/// duration, where upstream recurses until the stack overflows.
const MAX_UPDATE_PASSES: usize = 2;

/// Identifies a state-change listener on one [`Timeline`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StateChangeListenerId(u64);

type StateChangeListener = Box<dyn FnMut(&Timeline)>;

/// An animation placed on a timeline (upstream `TimelineAnimationItem`).
struct AnimationItem {
    start_time: f64,
    properties: Vec<AnimationProperty>,
    /// Values read when the animation first started. Kept across restarts, as
    /// upstream keeps `initialValues`.
    initial_values: Option<Vec<f64>>,
    duration: f64,
    ease: Easing,
    max_loops: f64,
    loop_delay: f64,
    alternate: bool,
    on_update: Option<AnimationUpdateCallback>,
    on_complete: Option<TimelineCallback>,
    on_start: Option<TimelineCallback>,
    on_loop: Option<TimelineCallback>,
    completed: bool,
    started: bool,
    current_loop: f64,
    once: bool,
}

/// A callback placed on a timeline (upstream `TimelineCallbackItem`).
struct CallbackItem {
    start_time: f64,
    callback: TimelineCallback,
    executed: bool,
}

enum TimelineItem {
    Animation(AnimationItem),
    Callback(CallbackItem),
}

/// A timeline synced into a parent (upstream `TimelineTimelineItem`).
struct SyncedTimeline {
    start_time: f64,
    timeline: Timeline,
    timeline_started: bool,
}

/// A timeline: a clock of its own that plays the animations, callbacks, and
/// synced timelines placed on it.
///
/// Upstream `Timeline`. Times are milliseconds, as upstream. Nothing advances
/// a timeline except [`update`](Self::update), which a
/// [`TimelineEngine`](super::TimelineEngine) or the application calls once per
/// frame.
///
/// # Differences from upstream
///
/// - Animations write typed [`AnimatedProperty`](super::AnimatedProperty)
///   handles, not object properties found by name.
/// - The timeline owns its callbacks, so a callback cannot reach the timeline
///   or its engine while an update runs. Upstream callbacks may call `play`,
///   `pause`, or `add` on the timeline in the middle of an update. A Rust
///   callback records what it wants, for example in a shared `Cell`, and the
///   application acts on it after the update.
/// - [`sync`](Self::sync) takes ownership of the synced timeline, so upstream's
///   "Timeline already synced" error cannot happen. The parent reaches it
///   through [`sub_timeline`](Self::sub_timeline) and
///   [`sub_timeline_mut`](Self::sub_timeline_mut).
/// - Upstream's public fields are methods. Only `duration` and `loop` have
///   setters; the playback state changes through `play`, `pause`, `restart`,
///   and `update`.
/// - Start times are numbers. Upstream accepts a string and treats it as 0.
pub struct Timeline {
    items: Vec<TimelineItem>,
    sub_timelines: Vec<SyncedTimeline>,
    current_time: f64,
    is_playing: bool,
    is_complete: bool,
    duration: f64,
    looping: bool,
    synced: bool,
    on_complete: Option<TimelineCallback>,
    on_pause: Option<TimelineCallback>,
    listeners: Vec<(StateChangeListenerId, StateChangeListener)>,
    next_listener_id: u64,
}

impl Default for Timeline {
    fn default() -> Self {
        Self::new(TimelineOptions::new())
    }
}

impl fmt::Debug for Timeline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Timeline")
            .field("items", &self.items.len())
            .field("sub_timelines", &self.sub_timelines.len())
            .field("current_time", &self.current_time)
            .field("is_playing", &self.is_playing)
            .field("is_complete", &self.is_complete)
            .field("duration", &self.duration)
            .field("loop", &self.looping)
            .field("synced", &self.synced)
            .field("listeners", &self.listeners.len())
            .finish_non_exhaustive()
    }
}

impl Timeline {
    /// A paused timeline at time 0 with nothing on it.
    ///
    /// As upstream's constructor, this never starts playback, whatever
    /// [`TimelineOptions::autoplay`] says;
    /// [`TimelineEngine::create_timeline`](super::TimelineEngine::create_timeline)
    /// applies it. A duration of 0 or `NaN` becomes 1000 ms, as upstream's
    /// `duration || 1000` does.
    #[must_use]
    pub fn new(options: TimelineOptions) -> Self {
        let TimelineOptions {
            duration,
            r#loop,
            autoplay: _,
            on_complete,
            on_pause,
        } = options;
        Self {
            items: Vec::new(),
            sub_timelines: Vec::new(),
            current_time: 0.0,
            is_playing: false,
            is_complete: false,
            duration: if duration == 0.0 || duration.is_nan() {
                DEFAULT_DURATION_MS
            } else {
                duration
            },
            looping: r#loop,
            synced: false,
            on_complete,
            on_pause,
            listeners: Vec::new(),
            next_listener_id: 0,
        }
    }

    /// The timeline's time in milliseconds (upstream `currentTime`).
    #[must_use]
    pub const fn current_time(&self) -> f64 {
        self.current_time
    }

    /// Whether [`update`](Self::update) advances the timeline (upstream
    /// `isPlaying`).
    #[must_use]
    pub const fn is_playing(&self) -> bool {
        self.is_playing
    }

    /// Whether a non-looping timeline has reached its end (upstream
    /// `isComplete`).
    #[must_use]
    pub const fn is_complete(&self) -> bool {
        self.is_complete
    }

    /// The length in milliseconds (upstream `duration`).
    #[must_use]
    pub const fn duration(&self) -> f64 {
        self.duration
    }

    /// Change the length in milliseconds, as assigning upstream `duration`
    /// does. Unlike [`Timeline::new`], 0 and `NaN` are kept as given.
    pub const fn set_duration(&mut self, duration: f64) {
        self.duration = duration;
    }

    /// Whether the timeline starts over at its end (upstream `loop`).
    #[must_use]
    pub const fn is_looping(&self) -> bool {
        self.looping
    }

    /// Change whether the timeline loops, as assigning upstream `loop` does.
    pub const fn set_loop(&mut self, looping: bool) {
        self.looping = looping;
    }

    /// Whether the timeline has been synced into a parent (upstream `synced`).
    #[must_use]
    pub const fn is_synced(&self) -> bool {
        self.synced
    }

    /// The number of animations and callbacks on the timeline (upstream
    /// `items.length`). Completed `once` animations are removed.
    #[must_use]
    pub fn item_count(&self) -> usize {
        self.items.len()
    }

    /// The number of synced timelines (upstream `subTimelines.length`).
    #[must_use]
    pub fn sub_timeline_count(&self) -> usize {
        self.sub_timelines.len()
    }

    /// The synced timeline at `index`, in the order [`sync`](Self::sync)
    /// added them.
    #[must_use]
    pub fn sub_timeline(&self, index: usize) -> Option<&Timeline> {
        self.sub_timelines.get(index).map(|synced| &synced.timeline)
    }

    /// The synced timeline at `index`, for changes such as adding animations.
    #[must_use]
    pub fn sub_timeline_mut(&mut self, index: usize) -> Option<&mut Timeline> {
        self.sub_timelines
            .get_mut(index)
            .map(|synced| &mut synced.timeline)
    }

    /// Call `listener` after each change of playback state (upstream
    /// `addStateChangeListener`).
    ///
    /// The state changes on [`play`](Self::play), [`pause`](Self::pause),
    /// [`restart`](Self::restart), and when a non-looping timeline completes.
    /// A wrap of a looping timeline is not a state change.
    pub fn add_state_change_listener(
        &mut self,
        listener: impl FnMut(&Timeline) + 'static,
    ) -> StateChangeListenerId {
        let id = StateChangeListenerId(self.next_listener_id);
        self.next_listener_id = self.next_listener_id.wrapping_add(1);
        self.listeners.push((id, Box::new(listener)));
        id
    }

    /// Remove a listener (upstream `removeStateChangeListener`). Returns
    /// whether it was registered.
    pub fn remove_state_change_listener(&mut self, id: StateChangeListenerId) -> bool {
        let before = self.listeners.len();
        self.listeners.retain(|(listener_id, _)| *listener_id != id);
        self.listeners.len() != before
    }

    /// Place an animation on the timeline, starting at `start_time`
    /// milliseconds (upstream `add`).
    ///
    /// The animation reads its start values when the timeline first reaches
    /// `start_time`, not now, and keeps them across restarts and loops.
    pub fn add(&mut self, options: AnimationOptions, start_time: f64) -> &mut Self {
        let AnimationOptions {
            duration,
            ease,
            on_update,
            on_complete,
            on_start,
            on_loop,
            r#loop,
            loop_delay,
            alternate,
            once,
            properties,
        } = options;
        self.items.push(TimelineItem::Animation(AnimationItem {
            start_time,
            properties,
            initial_values: None,
            duration,
            ease,
            max_loops: r#loop.max_loops(),
            loop_delay: or_zero(loop_delay),
            alternate,
            on_update,
            on_complete,
            on_start,
            on_loop,
            completed: false,
            started: false,
            current_loop: 0.0,
            once,
        }));
        self
    }

    /// Place an animation that starts at the current time and is removed once
    /// it completes (upstream `once`).
    pub fn once(&mut self, options: AnimationOptions) -> &mut Self {
        let start_time = self.current_time;
        self.add(options.with_once(true), start_time)
    }

    /// Place a callback that runs once when the timeline reaches `start_time`
    /// milliseconds (upstream `call`). A restart or a loop runs it again.
    pub fn call(&mut self, callback: impl FnMut() + 'static, start_time: f64) -> &mut Self {
        self.items.push(TimelineItem::Callback(CallbackItem {
            start_time,
            callback: Box::new(callback),
            executed: false,
        }));
        self
    }

    /// Play `timeline` inside this one, starting at `start_time` milliseconds
    /// of this timeline (upstream `sync`).
    ///
    /// This timeline then drives the synced one: it starts it when it reaches
    /// `start_time`, passes on its updates, pauses it on
    /// [`pause`](Self::pause), and restarts it when it restarts or loops.
    pub fn sync(&mut self, mut timeline: Timeline, start_time: f64) -> &mut Self {
        timeline.synced = true;
        self.sub_timelines.push(SyncedTimeline {
            start_time,
            timeline,
            timeline_started: false,
        });
        self
    }

    /// Start or resume playback (upstream `play`).
    ///
    /// A completed timeline restarts from 0. Synced timelines that had started
    /// resume too.
    pub fn play(&mut self) -> &mut Self {
        if self.is_complete {
            return self.restart();
        }
        for synced in &mut self.sub_timelines {
            if synced.timeline_started {
                synced.timeline.play();
            }
        }
        self.is_playing = true;
        self.notify_state_change();
        self
    }

    /// Stop playback where it is, and pause every synced timeline (upstream
    /// `pause`). Calls the `on_pause` callback each time.
    pub fn pause(&mut self) -> &mut Self {
        for synced in &mut self.sub_timelines {
            synced.timeline.pause();
        }
        self.is_playing = false;
        if let Some(callback) = self.on_pause.as_mut() {
            callback();
        }
        self.notify_state_change();
        self
    }

    /// Rewind every item, so animations start again and callbacks run again
    /// (upstream `resetItems`). Synced timelines restart and are left paused
    /// until this timeline reaches them again.
    pub fn reset_items(&mut self) {
        for item in &mut self.items {
            match item {
                TimelineItem::Callback(callback) => callback.executed = false,
                TimelineItem::Animation(animation) => {
                    animation.completed = false;
                    animation.started = false;
                    animation.current_loop = 0.0;
                }
            }
        }
        for synced in &mut self.sub_timelines {
            synced.timeline_started = false;
            synced.timeline.restart();
            synced.timeline.pause();
        }
    }

    /// Go back to time 0 and play (upstream `restart`).
    pub fn restart(&mut self) -> &mut Self {
        self.is_complete = false;
        self.current_time = 0.0;
        self.is_playing = true;
        self.reset_items();
        self.notify_state_change();
        self
    }

    /// Advance the timeline by `delta_ms` milliseconds (upstream `update`).
    ///
    /// Synced timelines are evaluated first, even while this timeline is
    /// paused, as upstream does. A looping timeline that passes its end starts
    /// over, and the time past the end counts toward the next run. A
    /// non-looping one stops at its end, completes, and calls `on_complete`.
    ///
    /// A negative delta moves the time back without undoing anything that
    /// already ran.
    pub fn update(&mut self, delta_ms: f64) {
        let mut delta = delta_ms;
        for _ in 0..MAX_UPDATE_PASSES {
            match self.update_pass(delta) {
                Some(overshoot) => delta = overshoot,
                None => return,
            }
        }
    }

    /// One upstream `update` call. Returns the time left over when a looping
    /// timeline wrapped, which upstream passes to a recursive `update`.
    fn update_pass(&mut self, delta: f64) -> Option<f64> {
        let sync_time = self.current_time + delta;
        for synced in &mut self.sub_timelines {
            evaluate_synced(synced, sync_time, delta);
        }

        if !self.is_playing {
            return None;
        }

        self.current_time += delta;
        let now = self.current_time;
        for item in &mut self.items {
            match item {
                TimelineItem::Animation(animation) => evaluate_animation(animation, now, delta),
                TimelineItem::Callback(callback) => evaluate_callback(callback, now),
            }
        }

        self.items.retain(|item| {
            !matches!(item, TimelineItem::Animation(animation) if animation.once && animation.completed)
        });

        if self.looping && self.current_time >= self.duration {
            let overshoot = self.current_time % self.duration;
            self.reset_items();
            self.current_time = 0.0;
            if overshoot > 0.0 {
                return Some(overshoot);
            }
        } else if !self.looping && self.current_time >= self.duration {
            self.current_time = self.duration;
            self.is_playing = false;
            self.is_complete = true;
            if let Some(callback) = self.on_complete.as_mut() {
                callback();
            }
            self.notify_state_change();
        }
        None
    }

    fn notify_state_change(&mut self) {
        if self.listeners.is_empty() {
            return;
        }
        // A listener sees the timeline read-only, so it cannot add or remove
        // listeners while the list is out.
        let mut listeners = std::mem::take(&mut self.listeners);
        for (_, listener) in &mut listeners {
            listener(self);
        }
        self.listeners = listeners;
    }
}

/// JavaScript `value || 0` for a number: `NaN` and both zeros become 0.
fn or_zero(value: f64) -> f64 {
    if value.is_nan() || value == 0.0 {
        0.0
    } else {
        value
    }
}

/// JavaScript `Math.max(0, Math.min(1, value))`: `NaN` stays `NaN`.
fn clamp_unit(value: f64) -> f64 {
    if value.is_nan() {
        value
    } else if value >= 1.0 {
        1.0
    } else if value <= 0.0 {
        0.0
    } else {
        value
    }
}

/// Upstream `applyAnimationAtProgress`.
fn apply_at_progress(
    item: &mut AnimationItem,
    progress: f64,
    reversed: bool,
    timeline_time: f64,
    delta_time: f64,
) {
    let eased = item.ease.apply(clamp_unit(progress));
    let final_progress = if reversed { 1.0 - eased } else { eased };

    if let Some(initial_values) = &item.initial_values {
        for (property, start) in item.properties.iter_mut().zip(initial_values) {
            let value = start + (property.end_value - start) * final_progress;
            property.target.set_value(value);
        }
    }

    if let Some(callback) = item.on_update.as_mut() {
        callback(JSAnimation::new(delta_time, eased, timeline_time));
    }
}

/// Upstream `evaluateAnimation`.
#[expect(
    clippy::float_cmp,
    reason = "upstream compares cycle numbers with ===, and they are whole numbers or infinity"
)]
fn evaluate_animation(item: &mut AnimationItem, timeline_time: f64, delta_time: f64) {
    if timeline_time < item.start_time {
        return;
    }

    let animation_time = timeline_time - item.start_time;
    let duration = or_zero(item.duration);

    if timeline_time >= item.start_time && !item.started {
        if item.initial_values.is_none() {
            item.initial_values = Some(
                item.properties
                    .iter()
                    .map(|property| property.target.value())
                    .collect(),
            );
        }
        if let Some(callback) = item.on_start.as_mut() {
            callback();
        }
        item.started = true;
    }

    if duration == 0.0 {
        if !item.completed {
            apply_at_progress(item, 1.0, false, timeline_time, delta_time);
            if let Some(callback) = item.on_complete.as_mut() {
                callback();
            }
            item.completed = true;
        }
        return;
    }

    let max_loops = item.max_loops;
    let cycle_time = duration + item.loop_delay;
    let mut current_cycle = (animation_time / cycle_time).floor();
    let mut time_in_cycle = animation_time % cycle_time;

    // A play other than the last one has ended.
    if item.on_loop.is_some() && current_cycle > item.current_loop && current_cycle < max_loops {
        if let Some(callback) = item.on_loop.as_mut() {
            callback();
        }
    }
    item.current_loop = current_cycle;

    // The last play has just ended. Upstream only takes this branch when the
    // animation has a completion callback; without one, the branch below
    // completes it once the last cycle, loop delay included, has passed.
    if item.on_complete.is_some()
        && !item.completed
        && current_cycle == max_loops - 1.0
        && time_in_cycle >= duration
    {
        let reversed = item.alternate && current_cycle % 2.0 == 1.0;
        apply_at_progress(item, 1.0, reversed, timeline_time, delta_time);
        if let Some(callback) = item.on_complete.as_mut() {
            callback();
        }
        item.completed = true;
        return;
    }

    if current_cycle >= max_loops {
        if !item.completed {
            let reversed = item.alternate && (max_loops - 1.0) % 2.0 == 1.0;
            apply_at_progress(item, 1.0, reversed, timeline_time, delta_time);
            if let Some(callback) = item.on_complete.as_mut() {
                callback();
            }
            item.completed = true;
        }
        return;
    }

    // Exactly on a cycle boundary, finish the previous cycle instead of
    // starting the next one.
    if time_in_cycle == 0.0 && animation_time > 0.0 && current_cycle < max_loops {
        current_cycle -= 1.0;
        time_in_cycle = cycle_time;
    }

    let reversed = item.alternate && current_cycle % 2.0 == 1.0;
    if time_in_cycle >= duration {
        apply_at_progress(item, 1.0, reversed, timeline_time, delta_time);
        return;
    }

    let progress = time_in_cycle / duration;
    apply_at_progress(item, progress, reversed, timeline_time, delta_time);
}

/// Upstream `evaluateCallback`.
fn evaluate_callback(item: &mut CallbackItem, timeline_time: f64) {
    if !item.executed && timeline_time >= item.start_time {
        (item.callback)();
        item.executed = true;
    }
}

/// Upstream `evaluateTimelineSync`.
fn evaluate_synced(item: &mut SyncedTimeline, timeline_time: f64, delta_time: f64) {
    if timeline_time < item.start_time {
        return;
    }

    if !item.timeline_started {
        item.timeline_started = true;
        item.timeline.play();
        let overshoot = timeline_time - item.start_time;
        item.timeline.update(overshoot);
        return;
    }

    item.timeline.update(delta_time);
}
