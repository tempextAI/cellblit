//! Timelines that animate numeric values over time.
//!
//! A [`Timeline`] has a clock of its own. Animations, callbacks, and synced
//! timelines are placed on it at start times, and each
//! [`update`](Timeline::update) advances the clock and writes the animated
//! values. A [`TimelineEngine`] owns a set of timelines and advances them
//! together.
//!
//! This module is the counterpart of upstream `animation/Timeline.ts`
//! (`anomalyco/opentui` `packages/core`, stable pin `da5507e1`; the file is
//! the same at the reviewed head `32d67005`):
//!
//! | Upstream export | Rust contract |
//! | --- | --- |
//! | `TimelineOptions` (`:3-9`) | [`TimelineOptions`] |
//! | `AnimationOptions` (`:11-23`) | [`AnimationOptions`], with [`AnimationLoop`] for `loop` and [`AnimatedProperty`] handles for the animated properties |
//! | `JSAnimation` (`:25-30`) | [`JSAnimation`] |
//! | `EasingFunctions` (`:70-111`) | [`Easing`] |
//! | `Timeline` (`:284-498`) | [`Timeline`] |
//! | `engine` (`:500-587`) | [`TimelineEngine`], owned by the application |
//! | `createTimeline` (`:589-598`) | [`TimelineEngine::create_timeline`] |
//!
//! # Units
//!
//! Times are milliseconds in an `f64`, as upstream. The renderer's frame
//! callbacks and [`Renderable::render`](crate::retained::Renderable::render)
//! receive seconds; [`TimelineEngine::attach`] converts them.
//!
//! # Driving timelines
//!
//! Nothing here schedules frames or reads a clock. Upstream's engine attaches
//! to a renderer that runs its own frame loop and asks it to keep rendering
//! while a timeline plays. In this crate the application owns the frame loop,
//! so it advances the engine in one of two ways:
//!
//! - [`TimelineEngine::attach`] registers a [`CliRenderer`](crate::retained::CliRenderer)
//!   frame callback, and each rendered frame advances the engine by the
//!   frame's delta from the renderer's clock.
//! - The application calls [`TimelineEngine::update`] or
//!   [`Timeline::update`] with a delta of its own choosing.
//!
//! [`TimelineEngine::has_running_timelines`] tells the loop whether another
//! frame is needed, which upstream signals with `requestLive` and `dropLive`.
//!
//! # Cancellation
//!
//! [`Timeline::pause`] stops a timeline where it is, and
//! [`TimelineEngine::unregister`] removes it from the engine. A `once`
//! animation ([`Timeline::once`] or [`AnimationOptions::once`]) removes itself
//! when it completes. Upstream has no other cancellation.
//!
//! # Compatibility boundary
//!
//! - Upstream animates any numeric property of any object, found by name.
//!   Rust animates [`AnimatedProperty`] handles, so [`JSAnimation`] has no
//!   `targets`: an `on_update` callback captures the handles it reads.
//! - Timelines and the engine own their callbacks, so a callback cannot reach
//!   its timeline or engine during an update. Upstream callbacks can.
//! - [`Timeline::sync`] takes ownership of the synced timeline.
//! - [`AnimationLoop::Times`] holds a whole number from 0 up. Upstream also
//!   accepts a fractional `loop` count, and a negative one, which completes
//!   the animation as soon as it starts. Neither is supported here.
//! - A looping timeline with a negative duration overflows the stack upstream.
//!   Rust runs at most two passes per update, so the call returns.
//! - [`Easing::InExpo`], [`Easing::OutExpo`], and [`Easing::OutElastic`] call
//!   the platform's `pow`. JavaScript engines compute `Math.pow` with code of
//!   their own, so for a few progress values the result differs in the last
//!   one or two bits. Bun differs from the macOS `pow` in 18 of 12,460
//!   progress values sampled, and Node versions differ from each other.
//! - Upstream recomputes the engine's live state only when a timeline changes
//!   state, so a playing timeline that is then synced keeps the renderer live
//!   until the next change. [`TimelineEngine::has_running_timelines`]
//!   evaluates the same condition each time it is called.

mod easing;
mod engine;
mod options;
mod spring;
mod timeline;

pub use easing::Easing;
pub use engine::{TimelineEngine, TimelineEngineDefaults, TimelineId};
pub use options::{
    AnimatedProperty, AnimationLoop, AnimationOptions, AnimationUpdateCallback,
    DEFAULT_DURATION_MS, JSAnimation, TimelineCallback, TimelineOptions,
};
pub use spring::{Spring, SpringError, SpringState};
pub use timeline::{StateChangeListenerId, Timeline};
