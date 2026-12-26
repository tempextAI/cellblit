use std::sync::{Arc, Mutex};

use super::*;
use crate::input::MouseButton;
use crate::retained::context::RenderContext;
use crate::retained::mouse::{RenderableMouseEvent, RenderableMouseEventType};
use crate::terminal::Capabilities;

fn make_slider(
    orientation: SliderOrientation,
    min: f64,
    max: f64,
    value: f64,
    view_port_size: f64,
    track: u32,
    changes: Arc<Mutex<Vec<f64>>>,
) -> SliderRenderable {
    let (width, height) = match orientation {
        SliderOrientation::Horizontal => (Some(track), Some(1)),
        SliderOrientation::Vertical => (Some(1), Some(track)),
    };
    let mut opts = SliderOptions::new(orientation);
    opts.renderable = RenderableOptions {
        left: 0,
        top: 0,
        width,
        height,
        ..Default::default()
    };
    opts.min = min;
    opts.max = max;
    opts.value = Some(value);
    opts.view_port_size = Some(view_port_size);
    opts.on_change = Some(Box::new(move |val| {
        if let Ok(mut log) = changes.lock() {
            log.push(val);
        }
    }));
    SliderRenderable::new(opts)
}

fn dispatch(
    slider: &mut SliderRenderable,
    kind: RenderableMouseEventType,
    pos: u32,
    orientation: SliderOrientation,
) {
    let (x, y) = match orientation {
        SliderOrientation::Horizontal => (pos, 0),
        SliderOrientation::Vertical => (0, pos),
    };
    let mut ev = RenderableMouseEvent::new(kind, MouseButton::Left, x, y);
    let mut ctx = RenderContext::new(80, 24, 80, 24, 0, Capabilities::default(), false);
    slider.on_mouse_default(&mut ev, &mut ctx);
}

/// GH #77: stationary clicks on thumb or track must not shift the value or emit
/// a second `change` event, and dragging measures offset from the unrounded
/// value-implied thumb start in both orientations.
#[test]
fn stationary_click_preserves_value_and_precision_drag_uses_exact_start() {
    for orientation in [SliderOrientation::Horizontal, SliderOrientation::Vertical] {
        // 1. Press and release on the thumb at value 50 on a 20-cell track:
        //    value stays 50 and zero `on_change` events fire.
        let thumb_log = Arc::new(Mutex::new(Vec::new()));
        let mut on_thumb = make_slider(
            orientation,
            0.0,
            100.0,
            50.0,
            10.0,
            20,
            Arc::clone(&thumb_log),
        );
        dispatch(
            &mut on_thumb,
            RenderableMouseEventType::Down,
            10,
            orientation,
        );
        dispatch(&mut on_thumb, RenderableMouseEventType::Up, 10, orientation);
        assert!(
            (on_thumb.value() - 50.0).abs() < 1e-9,
            "{orientation:?}: thumb click shifted value to {}",
            on_thumb.value()
        );
        assert!(
            thumb_log.lock().map_or_default(|g| g.clone()).is_empty(),
            "{orientation:?}: stationary thumb click must emit no change event"
        );

        // 2. Click on the track at cell 15 of 20: exactly one `on_change`
        //    at 75.0, no second snap on release.
        let track_log = Arc::new(Mutex::new(Vec::new()));
        let mut on_track = make_slider(
            orientation,
            0.0,
            100.0,
            0.0,
            10.0,
            20,
            Arc::clone(&track_log),
        );
        dispatch(
            &mut on_track,
            RenderableMouseEventType::Down,
            15,
            orientation,
        );
        dispatch(&mut on_track, RenderableMouseEventType::Up, 15, orientation);
        let events = track_log.lock().map_or_default(|g| g.clone());
        assert_eq!(
            events.len(),
            1,
            "{orientation:?}: track click must emit exactly one change event, got {events:?}"
        );
        assert!(
            (on_track.value() - 75.0).abs() < 1e-9 && (events[0] - 75.0).abs() < 1e-9,
            "{orientation:?}: expected 75.0, got {} / {:?}",
            on_track.value(),
            events
        );

        // 3. Precision drag from value 100 on a 50-cell track (0..1000, viewport 10):
        //    exact start is 9.9 half-cells (rounded would be 10.0). Grab at cell 5
        //    and drag +2 cells to cell 7 -> 13.9 / 99 * 1000 = 140.404..., not 141.414...
        let drag_log = Arc::new(Mutex::new(Vec::new()));
        let mut drag = make_slider(
            orientation,
            0.0,
            1000.0,
            100.0,
            10.0,
            50,
            Arc::clone(&drag_log),
        );
        dispatch(&mut drag, RenderableMouseEventType::Down, 5, orientation);
        dispatch(&mut drag, RenderableMouseEventType::Drag, 7, orientation);
        dispatch(&mut drag, RenderableMouseEventType::Up, 7, orientation);
        let expected = (13.9 / 99.0) * 1000.0;
        assert!(
            (drag.value() - expected).abs() < 0.05,
            "{orientation:?}: precision drag expected ~140.4 ({expected:.3}), got {:.3}",
            drag.value()
        );
    }
}
