//! The timeline engine: the set of timelines that one frame hook advances.
//!
//! This is the Rust form of upstream `TimelineEngine`, `engine`, and
//! `createTimeline` (`animation/Timeline.ts:500-598`). Upstream keeps one
//! engine per JavaScript module and attaches it to a renderer that schedules
//! its own frames. This crate prescribes no frame loop, so the application
//! owns its engines and advances them, either through a renderer frame
//! callback ([`TimelineEngine::attach`]) or by calling
//! [`TimelineEngine::update`] itself.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use super::options::TimelineOptions;
use super::timeline::Timeline;
use crate::retained::CliRenderer;

/// Milliseconds in one second, for converting a renderer frame delta.
const MS_PER_SECOND: f64 = 1000.0;

/// Identifies a timeline that a [`TimelineEngine`] owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TimelineId(u64);

impl TimelineId {
    /// The raw number, for diagnostics.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Engine settings that upstream exposes as `engine.defaults`.
///
/// Carried, not applied: upstream reads none of them either.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TimelineEngineDefaults {
    /// Upstream `defaults.frameRate`. Default 60.
    pub frame_rate: u32,
}

impl Default for TimelineEngineDefaults {
    fn default() -> Self {
        Self { frame_rate: 60 }
    }
}

/// A set of timelines advanced together, the Rust form of upstream
/// `TimelineEngine` and its `engine` instance.
///
/// The engine owns its timelines. [`create_timeline`](Self::create_timeline)
/// and [`register`](Self::register) return a [`TimelineId`], and
/// [`get_mut`](Self::get_mut) reaches the timeline to add animations or to
/// play and pause it.
///
/// # Driving the engine
///
/// [`update`](Self::update) advances every registered timeline that is not
/// synced into another one. Its argument is milliseconds, as upstream.
/// [`attach`](Self::attach) calls it from a [`CliRenderer`] frame callback,
/// which passes seconds; `attach` converts them.
///
/// # Differences from upstream
///
/// - There is no process-wide engine. The application creates one and passes
///   it where it is needed.
/// - Upstream asks the renderer to keep rendering while a timeline plays
///   (`requestLive` and `dropLive`). This crate prescribes no frame loop, so
///   [`has_running_timelines`](Self::has_running_timelines) reports the same
///   condition and the application's loop decides when to render.
/// - [`detach`](Self::detach) takes no renderer, so it cannot unregister the
///   frame callback. The callback stays registered and does nothing.
///   [`detach_from`](Self::detach_from) also removes the callback, as
///   upstream `detach` does. Each [`attach`](Self::attach) registers one more
///   callback, so repeated attach and `detach` cycles grow the renderer's
///   callback list until [`CliRenderer::clear_frame_callbacks`] or
///   [`CliRenderer::destroy`].
/// - The renderer runs its lifecycle pass before its frame callbacks, so an
///   `on_lifecycle_pass` hook reads the values of the previous frame. Upstream
///   runs the frame callbacks first and the lifecycle pass inside the root's
///   render.
#[derive(Debug, Default)]
pub struct TimelineEngine {
    timelines: Vec<(TimelineId, Timeline)>,
    next_id: u64,
    /// The token that the current attachment's frame callback holds. It dies
    /// when the renderer drops that callback.
    attachment: Weak<()>,
    /// The renderer's id for the callback that the last
    /// [`attach`](Self::attach) registered.
    callback_id: Option<usize>,
    /// Upstream `engine.defaults`.
    pub defaults: TimelineEngineDefaults,
}

impl TimelineEngine {
    /// An engine with no timelines, not attached to a renderer.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a timeline from `options`, start it if `options.autoplay` is
    /// set, and register it (upstream `createTimeline`).
    pub fn create_timeline(&mut self, options: TimelineOptions) -> TimelineId {
        let autoplay = options.autoplay;
        let mut timeline = Timeline::new(options);
        if autoplay {
            timeline.play();
        }
        self.register(timeline)
    }

    /// Take ownership of `timeline` and advance it on every
    /// [`update`](Self::update) (upstream `register`).
    pub fn register(&mut self, timeline: Timeline) -> TimelineId {
        let id = TimelineId(self.next_id);
        self.next_id = self.next_id.wrapping_add(1);
        self.timelines.push((id, timeline));
        id
    }

    /// Stop advancing a timeline and hand it back (upstream `unregister`).
    /// This is how a timeline is cancelled for good.
    pub fn unregister(&mut self, id: TimelineId) -> Option<Timeline> {
        let index = self.position(id)?;
        Some(self.timelines.remove(index).1)
    }

    /// Drop every timeline (upstream `clear`).
    pub fn clear(&mut self) {
        self.timelines.clear();
    }

    /// The timeline registered as `id`.
    #[must_use]
    pub fn get(&self, id: TimelineId) -> Option<&Timeline> {
        let index = self.position(id)?;
        self.timelines.get(index).map(|(_, timeline)| timeline)
    }

    /// The timeline registered as `id`, for changes.
    #[must_use]
    pub fn get_mut(&mut self, id: TimelineId) -> Option<&mut Timeline> {
        let index = self.position(id)?;
        self.timelines.get_mut(index).map(|(_, timeline)| timeline)
    }

    /// The number of registered timelines.
    #[must_use]
    pub fn len(&self) -> usize {
        self.timelines.len()
    }

    /// Whether no timeline is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.timelines.is_empty()
    }

    /// Advance every registered timeline that is not synced into another one
    /// by `delta_ms` milliseconds, in registration order (upstream `update`).
    pub fn update(&mut self, delta_ms: f64) {
        for (_, timeline) in &mut self.timelines {
            if !timeline.is_synced() {
                timeline.update(delta_ms);
            }
        }
    }

    /// Whether any registered, unsynced timeline is playing and not complete.
    ///
    /// Upstream requests continuous rendering from the renderer while this is
    /// true and drops the request when it becomes false. Here the
    /// application's loop reads it to decide whether to keep rendering frames.
    #[must_use]
    pub fn has_running_timelines(&self) -> bool {
        self.timelines.iter().any(|(_, timeline)| {
            !timeline.is_synced() && timeline.is_playing() && !timeline.is_complete()
        })
    }

    /// Advance `engine` from `renderer`'s frame callbacks (upstream `attach`).
    ///
    /// Each [`CliRenderer::render_frame`] or
    /// [`CliRenderer::render_frame_headless`] then calls
    /// [`update`](Self::update) with the frame's delta converted from seconds
    /// to milliseconds, after the lifecycle pass and before the tree draws.
    /// The renderer's clock ([`CliRenderer::set_clock`]) therefore sets the
    /// pace.
    ///
    /// Attaching again replaces the earlier attachment, as upstream does: the
    /// earlier callback stays registered but does nothing. The callback holds
    /// only a weak reference, so it also does nothing once the engine is
    /// dropped, and it skips a frame if the engine is borrowed at that moment.
    ///
    /// Returns the renderer's callback id, or `None`, with nothing
    /// registered, when `engine` is already borrowed.
    pub fn attach(engine: &Rc<RefCell<Self>>, renderer: &mut CliRenderer) -> Option<usize> {
        let token = Rc::new(());
        let mut attached = engine.try_borrow_mut().ok()?;
        attached.attachment = Rc::downgrade(&token);
        let weak = Rc::downgrade(engine);
        let id = renderer.set_frame_callback(move |delta_seconds| {
            let Some(shared) = weak.upgrade() else {
                return;
            };
            let Ok(mut this) = shared.try_borrow_mut() else {
                return;
            };
            if std::ptr::eq(this.attachment.as_ptr(), Rc::as_ptr(&token)) {
                this.update(delta_seconds * MS_PER_SECOND);
            }
        });
        attached.callback_id = Some(id);
        Some(id)
    }

    /// Stop the frame callback from [`attach`](Self::attach) advancing this
    /// engine (upstream `detach`).
    pub fn detach(&mut self) {
        self.attachment = Weak::new();
    }

    /// Remove the frame callback of the last [`attach`](Self::attach) from
    /// `renderer`, then [`detach`](Self::detach) (upstream `detach`).
    ///
    /// Pass the renderer that `attach` used. Callback ids belong to one
    /// renderer, so another renderer could hold a callback with the same id.
    pub fn detach_from(&mut self, renderer: &mut CliRenderer) {
        if let Some(id) = self.callback_id.take() {
            renderer.remove_frame_callback(id);
        }
        self.detach();
    }

    /// Whether a frame callback from [`attach`](Self::attach) advances this
    /// engine.
    ///
    /// False after [`detach`](Self::detach) or
    /// [`detach_from`](Self::detach_from), and also once the renderer has
    /// dropped the callback: after [`CliRenderer::clear_frame_callbacks`],
    /// after [`CliRenderer::destroy`], or when the renderer is dropped.
    #[must_use]
    pub fn is_attached(&self) -> bool {
        self.attachment.strong_count() > 0
    }

    fn position(&self, id: TimelineId) -> Option<usize> {
        self.timelines
            .iter()
            .position(|(timeline_id, _)| *timeline_id == id)
    }
}
