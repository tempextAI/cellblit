//! Key, mouse and hold-repeat input for
//! [`ScrollBarRenderable`](super::ScrollBarRenderable): upstream
//! `handleKeyPress` and the arrow mouse handlers (`ScrollBar.ts`).

use crate::input::{KeyCode, KeyEvent};
use crate::retained::arrow::ArrowRenderable;
use crate::retained::base::Renderable;
use crate::retained::context::RenderContext;
use crate::retained::mouse::{RenderableMouseEvent, RenderableMouseEventType};
use crate::retained::slider::{SliderOrientation, js_eq};

use super::ScrollUnit;

/// Held time of the first repeat, upstream's `setTimeout(.., 500)` (:191,
/// :211).
const FIRST_REPEAT: f64 = 0.5;

/// Time between later repeats, upstream's `setInterval(.., 200)` (:194,
/// :214).
const REPEAT_INTERVAL: f64 = 0.2;

/// A press held on an arrow: upstream's stored timer handle (:181-224). The
/// hold repeat reads it; any release the bar receives clears it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ArrowHold {
    /// -1 for the start arrow, 1 for the end arrow.
    pub(super) sign: f64,
    /// Seconds the press has been held.
    pub(super) held: f64,
    /// Held time at which the next interval repeat is due; `None` until the
    /// first repeat has run.
    pub(super) due: Option<f64>,
}

impl super::ScrollBarRenderable {
    /// Upstream `handleKeyPress` (:267-304): scroll for a navigation key and
    /// return whether the key was one the bar takes.
    ///
    /// `Left`/`h` and `Right`/`l` move a horizontal bar, and `Up`/`k` and
    /// `Down`/`j` a vertical one, by a fifth of the viewport; on the other
    /// orientation they return `false`. `PageUp` and `PageDown` move by half
    /// the viewport and `Home` and `End` by the whole content, on either
    /// orientation. Every matched key returns `true`, even when the position
    /// does not move. Upstream reads only the key name, so modifiers and the
    /// event type are ignored; only the lower-case letters match. Upstream's
    /// bar is focusable (:26) and receives keys through focus; focus was
    /// removed from the retained tree (written exception R001), so the
    /// application calls this method.
    pub fn handle_key_press(&mut self, key: &KeyEvent) -> bool {
        match key_scroll(key, self.orientation()) {
            Some((delta, unit)) => {
                self.scroll_by(delta, unit);
                true
            }
            None => false,
        }
    }

    /// Route a mouse event to an arrow or to the slider.
    ///
    /// A press inside a visible arrow's cell runs upstream's arrow press
    /// (:185-198, :205-218): stop the event, prevent its default action,
    /// scroll half a viewport back (start arrow) or on (end arrow), and start
    /// the hold. Any release the bar receives ends the hold; upstream ends it
    /// in the arrow's own release handler (:200-203, :220-223), and whether a
    /// release off the arrow reaches that handler is not shown in source, so
    /// this rule is unverified. Every event other than an arrow press goes to
    /// the slider (`Slider.ts:129-165`), and the bar then takes the slider's
    /// value change as its position (:130-134).
    pub(super) fn route_mouse(
        &mut self,
        event: &mut RenderableMouseEvent,
        ctx: &mut RenderContext,
    ) {
        if event.kind == RenderableMouseEventType::Down {
            let (x, y) = event.local_position();
            let sign = if arrow_contains(&self.start_arrow, x, y) {
                Some(-1.0)
            } else if arrow_contains(&self.end_arrow, x, y) {
                Some(1.0)
            } else {
                None
            };
            if let Some(sign) = sign {
                event.stop_propagation();
                event.prevent_default();
                let before = self.scroll_position;
                self.scroll_by(sign * 0.5, ScrollUnit::Viewport);
                self.hold = Some(ArrowHold {
                    sign,
                    held: 0.0,
                    due: None,
                });
                if !js_eq(before, self.scroll_position) {
                    ctx.request_render();
                }
                return;
            }
        }
        if event.kind == RenderableMouseEventType::Up {
            self.hold.take();
        }
        self.slider.on_mouse_default(event, ctx);
        self.drain_slider_change();
    }

    /// Advance an arrow hold by one lifecycle pass of `delta_time` seconds.
    ///
    /// Upstream repeats with timers (:191-197, :211-217): half a viewport
    /// once the press has been held 0.5 s, then a fifth of a viewport every
    /// 0.2 s. The retained tree has no timers, so each pass adds its
    /// `delta_time` to the held time. The first pass at which the held time
    /// reaches 0.5 s scrolls half a viewport and makes the next repeat due
    /// at 0.7 s; each later pass at which the held time reaches the due time
    /// scrolls a fifth of a viewport and moves the due time on by 0.2 s. A
    /// pass fires at most one repeat, so after a long stall the hold catches
    /// up one repeat per pass; how many interval calls upstream runs after a
    /// stall is not shown in source. While a hold is active every pass asks
    /// for another render, so the passes keep coming. With no hold the pass
    /// does nothing.
    pub(super) fn advance_hold(&mut self, delta_time: f64, ctx: &mut RenderContext) {
        let Some(mut hold) = self.hold else {
            return;
        };
        if delta_time.is_finite() && delta_time > 0.0 {
            hold.held += delta_time;
        }
        match hold.due {
            None if hold.held >= FIRST_REPEAT => {
                self.scroll_by(hold.sign * 0.5, ScrollUnit::Viewport);
                hold.due = Some(FIRST_REPEAT + REPEAT_INTERVAL);
            }
            Some(due) if hold.held >= due => {
                self.scroll_by(hold.sign * 0.2, ScrollUnit::Viewport);
                hold.due = Some(due + REPEAT_INTERVAL);
            }
            _ => {}
        }
        self.hold = Some(hold);
        ctx.request_render();
    }
}

/// Whether `arrow` is visible and its cell holds `(x, y)`, in the bar's
/// coordinate space.
fn arrow_contains(arrow: &ArrowRenderable, x: i64, y: i64) -> bool {
    let state = &arrow.state;
    let left = i64::from(state.left);
    let top = i64::from(state.top);
    let right = left.saturating_add(i64::from(state.width.unwrap_or(0)));
    let bottom = top.saturating_add(i64::from(state.height.unwrap_or(0)));
    arrow.visible() && x >= left && x < right && y >= top && y < bottom
}

/// The scroll a key asks of a bar running `orientation`, as a delta and its
/// unit: upstream `handleKeyPress` (:267-304), shared by
/// [`ScrollBarRenderable::handle_key_press`](super::ScrollBarRenderable::handle_key_press)
/// and the scroll box.
///
/// `Left`/`h` and `Right`/`l` give a fifth of the viewport on a horizontal
/// bar, and `Up`/`k` and `Down`/`j` on a vertical one; on the other
/// orientation they give `None`. `PageUp` and `PageDown` give half the
/// viewport and `Home` and `End` the whole content, on either orientation.
/// Every other key gives `None`.
///
/// The module is private and `scroll_bar.rs` re-exports this function as
/// `pub(crate)`, so it is not part of the public API.
#[must_use]
pub fn key_scroll(key: &KeyEvent, orientation: SliderOrientation) -> Option<(f64, ScrollUnit)> {
    let along = |wanted: SliderOrientation, delta: f64| {
        (orientation == wanted).then_some((delta, ScrollUnit::Viewport))
    };
    match key.code {
        KeyCode::Left | KeyCode::Char('h') => along(SliderOrientation::Horizontal, -1.0 / 5.0),
        KeyCode::Right | KeyCode::Char('l') => along(SliderOrientation::Horizontal, 1.0 / 5.0),
        KeyCode::Up | KeyCode::Char('k') => along(SliderOrientation::Vertical, -1.0 / 5.0),
        KeyCode::Down | KeyCode::Char('j') => along(SliderOrientation::Vertical, 1.0 / 5.0),
        KeyCode::PageUp => Some((-1.0 / 2.0, ScrollUnit::Viewport)),
        KeyCode::PageDown => Some((1.0 / 2.0, ScrollUnit::Viewport)),
        KeyCode::Home => Some((-1.0, ScrollUnit::Content)),
        KeyCode::End => Some((1.0, ScrollUnit::Content)),
        _ => None,
    }
}
