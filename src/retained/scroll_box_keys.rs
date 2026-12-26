//! Key scrolling for [`ScrollBoxRenderable`](super::ScrollBoxRenderable):
//! upstream `ScrollBoxRenderable.handleKeyPress` (`ScrollBox.ts:593-607`).

use crate::input::KeyEvent;
use crate::retained::scroll_bar::key_scroll;
use crate::retained::slider::SliderOrientation;

impl super::ScrollBoxRenderable {
    /// Scroll for a navigation key and return whether the key was one the
    /// scroll box takes: upstream `handleKeyPress` (`ScrollBox.ts:593-607`).
    ///
    /// The key goes to the vertical axis first and then to the horizontal axis,
    /// through the key table of the scroll bar (`ScrollBar.ts:267-304`).
    /// `Up`/`k` and `Down`/`j` move the top offset and `Left`/`h` and
    /// `Right`/`l` the left offset, by a fifth of the viewport. `PageUp` and
    /// `PageDown` move by half the viewport and `Home` and `End` by the whole
    /// content; the table has no orientation check for them, so the vertical
    /// axis always takes them and they never reach the horizontal axis. The move
    /// uses [`ScrollBoxRenderable::scroll_by_unit`](super::ScrollBoxRenderable::scroll_by_unit),
    /// so it is clamped and rounded and keeps no fraction. A handled key resets
    /// the wheel acceleration, drops the carried wheel fractions on both axes and
    /// recomputes the manual-scroll state (`ScrollBox.ts:596-598`, `:602-604`).
    /// Every key in the table returns `true`, even when the offset does not move.
    ///
    /// # Differences from upstream
    ///
    /// - Upstream hands the key to its two scroll bar children. This scroll box
    ///   owns no bars, so it applies the same key table to its own two offsets.
    /// - Upstream's scroll box is focusable and receives keys through focus.
    ///   Focus is not part of the retained tree (written exception R001), so the
    ///   application calls this method.
    pub fn handle_key_press(&mut self, key: &KeyEvent) -> bool {
        if let Some((delta, unit)) = key_scroll(key, SliderOrientation::Vertical) {
            self.scroll_by_unit(0.0, delta, unit);
        } else if let Some((delta, unit)) = key_scroll(key, SliderOrientation::Horizontal) {
            self.scroll_by_unit(delta, 0.0, unit);
        } else {
            return false;
        }
        self.scroll_accel.reset();
        self.reset_scroll_accumulators();
        self.sync_manual_scroll_state();
        true
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use crate::input::{KeyCode, KeyEvent, KeyModifiers, ScrollAcceleration};
    use crate::retained::base::RenderableOptions;
    use crate::retained::mouse::{ScrollDirection, ScrollInfo};
    use crate::retained::scroll_box::{ScrollBoxOptions, ScrollBoxRenderable, ScrollbarVisibility};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// A policy that halves every delta, so the accumulators carry fractions.
    #[derive(Debug)]
    struct HalfAccel;

    impl ScrollAcceleration for HalfAccel {
        fn tick(&mut self, _now: Instant) -> f64 {
            0.5
        }

        fn reset(&mut self) {}
    }

    /// Outer `width`x`height`, content `content_width`x`content_height`, both
    /// bars off so the viewport is the outer size.
    fn scroll_box(
        width: u32,
        height: u32,
        content_width: u32,
        content_height: u32,
    ) -> ScrollBoxRenderable {
        ScrollBoxRenderable::new(
            "s",
            RenderableOptions {
                width: Some(width),
                height: Some(height),
                ..Default::default()
            },
            ScrollBoxOptions {
                content_width,
                content_height,
                vertical_scrollbar: ScrollbarVisibility::Never,
                horizontal_scrollbar: ScrollbarVisibility::Never,
                ..Default::default()
            },
        )
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::empty())
    }

    #[test]
    fn arrow_and_letter_keys_move_a_fifth_of_the_viewport() -> TestResult {
        let mut scroll = scroll_box(10, 10, 10, 30);

        assert!(scroll.handle_key_press(&key(KeyCode::Down)));
        assert_eq!(scroll.scroll_top(), 2);
        assert!(scroll.handle_key_press(&KeyEvent::char('j')));
        assert_eq!(scroll.scroll_top(), 4);
        assert!(scroll.handle_key_press(&key(KeyCode::Up)));
        assert_eq!(scroll.scroll_top(), 2);
        assert!(scroll.handle_key_press(&KeyEvent::char('k')));
        assert_eq!(scroll.scroll_top(), 0);
        assert_eq!(scroll.scroll_left(), 0);
        Ok(())
    }

    #[test]
    fn a_fifth_of_a_small_viewport_is_rounded() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 20);
        assert!(scroll.handle_key_press(&key(KeyCode::Down)));
        assert_eq!(scroll.scroll_top(), 1);
        assert!(scroll.handle_key_press(&key(KeyCode::Down)));
        assert_eq!(scroll.scroll_top(), 2);

        let mut short = scroll_box(10, 2, 10, 20);
        assert!(short.handle_key_press(&key(KeyCode::Down)));
        assert_eq!(short.scroll_top(), 0);
        Ok(())
    }

    #[test]
    fn page_and_end_keys() -> TestResult {
        let mut scroll = scroll_box(10, 5, 10, 20);
        assert_eq!(scroll.max_scroll_top(), 15);

        assert!(scroll.handle_key_press(&key(KeyCode::PageDown)));
        assert_eq!(scroll.scroll_top(), 3);
        assert!(scroll.handle_key_press(&key(KeyCode::PageUp)));
        assert_eq!(scroll.scroll_top(), 1);
        assert!(scroll.handle_key_press(&key(KeyCode::End)));
        assert_eq!(scroll.scroll_top(), 15);
        assert!(scroll.handle_key_press(&key(KeyCode::Home)));
        assert_eq!(scroll.scroll_top(), 0);
        Ok(())
    }

    #[test]
    fn horizontal_keys_move_the_left_offset() -> TestResult {
        let mut scroll = scroll_box(10, 10, 40, 10);

        assert!(scroll.handle_key_press(&key(KeyCode::Right)));
        assert_eq!(scroll.scroll_left(), 2);
        assert!(scroll.handle_key_press(&KeyEvent::char('l')));
        assert_eq!(scroll.scroll_left(), 4);
        assert!(scroll.handle_key_press(&key(KeyCode::Left)));
        assert_eq!(scroll.scroll_left(), 2);
        assert!(scroll.handle_key_press(&KeyEvent::char('h')));
        assert_eq!(scroll.scroll_left(), 0);
        assert_eq!(scroll.scroll_top(), 0);
        Ok(())
    }

    #[test]
    fn page_and_home_keys_never_reach_the_horizontal_axis() -> TestResult {
        let mut scroll = scroll_box(10, 10, 40, 10);
        assert_eq!(scroll.max_scroll_top(), 0);
        scroll.set_scroll_left(5);
        assert_eq!(scroll.scroll_left(), 5);

        assert!(scroll.handle_key_press(&key(KeyCode::PageDown)));
        assert_eq!(scroll.scroll_top(), 0);
        assert_eq!(scroll.scroll_left(), 5);
        assert!(scroll.handle_key_press(&key(KeyCode::End)));
        assert_eq!(scroll.scroll_left(), 5);
        assert!(scroll.handle_key_press(&key(KeyCode::Home)));
        assert_eq!(scroll.scroll_left(), 5);
        Ok(())
    }

    #[test]
    fn other_keys_are_not_handled() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 20);
        scroll.set_scroll_top(3);

        assert!(!scroll.handle_key_press(&key(KeyCode::Enter)));
        assert!(!scroll.handle_key_press(&KeyEvent::char('x')));
        assert_eq!(scroll.scroll_top(), 3);

        scroll.set_scroll_top(0);
        assert!(scroll.handle_key_press(&key(KeyCode::Up)));
        assert_eq!(scroll.scroll_top(), 0);
        Ok(())
    }

    #[test]
    fn a_handled_key_drops_the_carried_wheel_fraction() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 20);
        scroll.set_scroll_acceleration(Box::new(HalfAccel));
        let down = ScrollInfo {
            direction: ScrollDirection::Down,
            delta: 1,
        };

        scroll.handle_wheel(down, false, Instant::now());
        assert_eq!(scroll.scroll_top(), 0);

        assert!(scroll.handle_key_press(&key(KeyCode::Up)));
        assert_eq!(scroll.scroll_top(), 0);

        scroll.handle_wheel(down, false, Instant::now());
        assert_eq!(scroll.scroll_top(), 0);
        scroll.handle_wheel(down, false, Instant::now());
        assert_eq!(scroll.scroll_top(), 1);
        Ok(())
    }
}
