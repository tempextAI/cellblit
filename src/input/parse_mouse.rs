//! Standalone mouse report parser with the upstream `MouseParser` rules.
//!
//! [`MouseParser`] turns one SGR or X10 mouse report into a [`RawMouseEvent`] with
//! the upstream event names (`down`, `up`, `move`, `drag`, `scroll`). Each
//! call decodes the bytes with a fresh [`InputParser`], so no parser state
//! (for example a bracketed paste start) carries over between calls. The only
//! state kept across calls is the set of pressed buttons, which turns SGR
//! motion with a held button into a drag.

use crate::input::{Event, InputParser};
use crate::terminal::{MouseButton, MouseEvent, MouseEventKind};

/// Kind of a raw mouse event, in the upstream order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseEventType {
    /// A button was pressed.
    Down,
    /// A button was released.
    Up,
    /// The pointer moved with no button held.
    Move,
    /// The pointer moved with a button held.
    Drag,
    /// A drag ended.
    DragEnd,
    /// A drag was dropped on a target.
    Drop,
    /// The pointer entered a target.
    Over,
    /// The pointer left a target.
    Out,
    /// The wheel turned.
    Scroll,
}

/// Wheel direction of a raw scroll event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RawScrollDirection {
    /// Wheel up.
    Up,
    /// Wheel down.
    Down,
    /// Wheel left.
    Left,
    /// Wheel right.
    Right,
}

/// Wheel direction and delta of a raw scroll event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RawScrollInfo {
    /// Wheel direction.
    pub direction: RawScrollDirection,
    /// Wheel steps; one per report.
    pub delta: u32,
}

/// Modifier keys held during a raw mouse event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RawMouseModifiers {
    /// Shift held.
    pub shift: bool,
    /// Alt held.
    pub alt: bool,
    /// Control held.
    pub ctrl: bool,
}

/// One decoded mouse report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RawMouseEvent {
    /// Kind of event.
    pub event_type: MouseEventType,
    /// Button number: 0 left, 1 middle, 2 right; 0 when no button is named,
    /// except -1 for X10 motion with no button.
    pub button: i32,
    /// Zero-based column.
    pub x: i32,
    /// Zero-based row.
    pub y: i32,
    /// Modifier keys held.
    pub modifiers: RawMouseModifiers,
    /// Wheel direction and delta for a scroll event.
    pub scroll: Option<RawScrollInfo>,
}

/// Mouse report parser that tracks pressed buttons across calls.
#[derive(Clone, Debug, Default)]
pub struct MouseParser {
    /// Bit `n` is set while button `n` (0-2) is pressed.
    pressed: u8,
}

impl MouseParser {
    /// Create a parser with no buttons pressed.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget every pressed button.
    pub fn reset(&mut self) {
        self.pressed = 0;
    }

    /// Decode the mouse report at the start of `data`.
    ///
    /// Returns `None` when `data` does not start with a complete mouse
    /// report. Bytes after the report are ignored.
    pub fn parse_mouse_event(&mut self, data: impl AsRef<[u8]>) -> Option<RawMouseEvent> {
        self.parse_at(data.as_ref()).map(|(event, _)| event)
    }

    /// Decode the mouse reports at the start of `data`, in order.
    ///
    /// Stops at the first bytes that do not start a complete mouse report;
    /// those bytes and everything after them are left for other input
    /// handling.
    pub fn parse_all_mouse_events(&mut self, data: impl AsRef<[u8]>) -> Vec<RawMouseEvent> {
        let data = data.as_ref();
        let mut events = Vec::new();
        let mut offset = 0;
        // Each pass uses at least one byte, so the loop runs at most
        // `data.len()` times.
        while let Some(rest) = data.get(offset..).filter(|rest| !rest.is_empty()) {
            match self.parse_at(rest) {
                Some((event, used)) => {
                    events.push(event);
                    offset += used.max(1);
                }
                None => break,
            }
        }
        events
    }

    /// Decode the mouse report at the start of `data` and return it with
    /// the number of bytes it used.
    fn parse_at(&mut self, data: &[u8]) -> Option<(RawMouseEvent, usize)> {
        let mut inner = InputParser::new();
        let Ok((Event::Mouse(mouse), consumed)) = inner.parse(data) else {
            return None;
        };
        let x10 = data.starts_with(b"\x1b[M");
        if !(x10 || data.starts_with(b"\x1b[<")) {
            return None;
        }
        let wheel_motion = !x10 && sgr_has_wheel_motion_bits(&data[..consumed]);
        Some((self.decode(&mouse, x10, wheel_motion), consumed))
    }

    /// Map a decoded report to the upstream event. X10 reports never drag,
    /// never change the pressed set, give button -1 for motion with no
    /// button, and give button 0 for every scroll.
    fn decode(&mut self, mouse: &MouseEvent, x10: bool, wheel_motion: bool) -> RawMouseEvent {
        let index = button_index(mouse.button);
        let number = index.map_or(0, i32::from);
        let scroll = |direction, sgr_button| {
            let button = if x10 { 0 } else { sgr_button };
            let info = RawScrollInfo {
                direction,
                delta: 1,
            };
            (MouseEventType::Scroll, button, Some(info))
        };
        let (event_type, button, scroll) = match mouse.kind {
            MouseEventKind::Press => {
                if let (Some(bit), false) = (index, x10) {
                    self.pressed |= 1 << bit;
                }
                (MouseEventType::Down, number, None)
            }
            MouseEventKind::Release => {
                // ConEmu sends every SGR release as X10's button 3 (`MouseButton::None`);
                // release the lowest held button so clicks complete and motion does not
                // stay stuck as Drag (upstream PR #2200).
                if !x10 && index.is_none() && self.pressed != 0 {
                    let lowest = u8::try_from(self.pressed.trailing_zeros()).unwrap_or(0);
                    self.pressed &= !(1 << lowest);
                    (MouseEventType::Up, i32::from(lowest), None)
                } else {
                    if let (Some(bit), false) = (index, x10) {
                        self.pressed &= !(1 << bit);
                    }
                    (MouseEventType::Up, number, None)
                }
            }
            MouseEventKind::Move if x10 => {
                (MouseEventType::Move, index.map_or(-1, i32::from), None)
            }
            MouseEventKind::Move if wheel_motion => {
                // GH #57 (upstream PR #1917): URxvt reports motion with the
                // wheel bit still set (e.g. ESC[<96;x;yM). Treat it as a drag
                // of the lowest held button (0..=2), or plain Move if none.
                if self.pressed != 0 {
                    let lowest = i32::try_from(self.pressed.trailing_zeros()).unwrap_or(0);
                    (MouseEventType::Drag, lowest, None)
                } else {
                    (MouseEventType::Move, 0, None)
                }
            }
            MouseEventKind::Move => {
                let event_type = if index.is_some() && self.pressed != 0 {
                    MouseEventType::Drag
                } else {
                    MouseEventType::Move
                };
                (event_type, number, None)
            }
            MouseEventKind::ScrollUp => scroll(RawScrollDirection::Up, 0),
            MouseEventKind::ScrollDown => scroll(RawScrollDirection::Down, 1),
            MouseEventKind::ScrollLeft => scroll(RawScrollDirection::Left, 2),
            MouseEventKind::ScrollRight => scroll(RawScrollDirection::Right, 0),
        };
        RawMouseEvent {
            event_type,
            button,
            x: i32::try_from(mouse.x).unwrap_or(i32::MAX),
            y: i32::try_from(mouse.y).unwrap_or(i32::MAX),
            modifiers: RawMouseModifiers {
                shift: mouse.shift,
                alt: mouse.alt,
                ctrl: mouse.ctrl,
            },
            scroll,
        }
    }
}

/// True when an SGR mouse report carries both scroll (64) and motion (32) bits
/// on its button parameter (URxvt wheel-bit motion, GH #57).
fn sgr_has_wheel_motion_bits(report: &[u8]) -> bool {
    let Some(rest) = report.strip_prefix(b"\x1b[<") else {
        return false;
    };
    let Some(sep) = rest.iter().position(|&b| b == b';') else {
        return false;
    };
    std::str::from_utf8(&rest[..sep])
        .ok()
        .and_then(|s| s.parse::<u8>().ok())
        .is_some_and(|cb| cb & 0b0110_0000 == 0b0110_0000)
}

/// Upstream button number of a pressable button.
fn button_index(button: MouseButton) -> Option<u8> {
    match button {
        MouseButton::Left => Some(0),
        MouseButton::Middle => Some(1),
        MouseButton::Right => Some(2),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error;

    #[test]
    fn sgr_press_motion_release_and_motion_follow_the_pressed_set() -> Result<(), Box<dyn Error>> {
        let mut parser = MouseParser::new();

        let down = parser
            .parse_mouse_event(b"\x1b[<0;10;5M")
            .ok_or("missing down")?;
        assert_eq!(down.event_type, MouseEventType::Down);
        assert_eq!((down.button, down.x, down.y), (0, 9, 4));
        assert!(!down.modifiers.shift && !down.modifiers.alt && !down.modifiers.ctrl);
        assert_eq!(down.scroll, None);

        let drag = parser
            .parse_mouse_event(b"\x1b[<32;11;5M")
            .ok_or("missing drag")?;
        assert_eq!(drag.event_type, MouseEventType::Drag);
        assert_eq!((drag.button, drag.x, drag.y), (0, 10, 4));

        let up = parser
            .parse_mouse_event(b"\x1b[<0;11;5m")
            .ok_or("missing up")?;
        assert_eq!(up.event_type, MouseEventType::Up);
        assert_eq!((up.button, up.x, up.y), (0, 10, 4));

        let motion = parser
            .parse_mouse_event(b"\x1b[<35;12;6M")
            .ok_or("missing move")?;
        assert_eq!(motion.event_type, MouseEventType::Move);
        assert_eq!((motion.button, motion.x, motion.y), (0, 11, 5));
        Ok(())
    }

    #[test]
    fn sgr_motion_is_move_on_a_fresh_parser_and_after_reset() -> Result<(), Box<dyn Error>> {
        let mut parser = MouseParser::new();

        let fresh = parser
            .parse_mouse_event(b"\x1b[<32;12;6M")
            .ok_or("missing fresh motion")?;
        assert_eq!(fresh.event_type, MouseEventType::Move);
        assert_eq!(fresh.button, 0);

        let down = parser
            .parse_mouse_event(b"\x1b[<0;10;5M")
            .ok_or("missing down")?;
        assert_eq!(down.event_type, MouseEventType::Down);

        parser.reset();
        let after_reset = parser
            .parse_mouse_event(b"\x1b[<32;12;6M")
            .ok_or("missing motion after reset")?;
        assert_eq!(after_reset.event_type, MouseEventType::Move);
        assert_eq!(after_reset.button, 0);
        Ok(())
    }

    #[test]
    fn sgr_modifier_bits_set_shift_alt_and_ctrl() -> Result<(), Box<dyn Error>> {
        let mut parser = MouseParser::new();

        let event = parser
            .parse_mouse_event(b"\x1b[<28;1;1M")
            .ok_or("missing down")?;
        assert_eq!(event.event_type, MouseEventType::Down);
        assert_eq!((event.button, event.x, event.y), (0, 0, 0));
        assert!(event.modifiers.shift);
        assert!(event.modifiers.alt);
        assert!(event.modifiers.ctrl);
        Ok(())
    }

    #[test]
    fn sgr_scroll_codes_give_direction_button_and_delta() -> Result<(), Box<dyn Error>> {
        let mut parser = MouseParser::new();
        let info = |event: &RawMouseEvent| event.scroll.map(|s| (s.direction, s.delta));

        let up = parser
            .parse_mouse_event(b"\x1b[<64;3;4M")
            .ok_or("missing scroll up")?;
        assert_eq!(up.event_type, MouseEventType::Scroll);
        assert_eq!((up.button, up.x, up.y), (0, 2, 3));
        assert_eq!(info(&up), Some((RawScrollDirection::Up, 1)));

        let down = parser
            .parse_mouse_event(b"\x1b[<65;3;4M")
            .ok_or("missing scroll down")?;
        assert_eq!(down.event_type, MouseEventType::Scroll);
        assert_eq!(down.button, 1);
        assert_eq!(info(&down), Some((RawScrollDirection::Down, 1)));

        let left = parser
            .parse_mouse_event(b"\x1b[<66;3;4M")
            .ok_or("missing scroll left")?;
        assert_eq!(left.button, 2);
        assert_eq!(info(&left), Some((RawScrollDirection::Left, 1)));

        let right = parser
            .parse_mouse_event(b"\x1b[<67;3;4M")
            .ok_or("missing scroll right")?;
        assert_eq!(right.button, 0);
        assert_eq!(info(&right), Some((RawScrollDirection::Right, 1)));
        Ok(())
    }

    #[test]
    fn non_mouse_and_malformed_input_gives_none() -> Result<(), Box<dyn Error>> {
        let mut parser = MouseParser::new();

        assert_eq!(parser.parse_mouse_event(b"abc"), None);
        assert_eq!(parser.parse_mouse_event(b""), None);
        assert_eq!(parser.parse_mouse_event(b"\x1b[A"), None);
        assert_eq!(parser.parse_mouse_event(b"\x1b[<0;10M"), None);
        assert_eq!(parser.parse_mouse_event(b"\x1b[<0;;5M"), None);
        assert_eq!(parser.parse_mouse_event(b"\x1b[<0;10;5"), None);
        assert_eq!(parser.parse_mouse_event(b"[<0;1;2M"), None);
        Ok(())
    }

    #[test]
    fn paste_start_does_not_carry_into_the_next_call() -> Result<(), Box<dyn Error>> {
        let mut parser = MouseParser::new();

        assert_eq!(parser.parse_mouse_event(b"\x1b[200~"), None);

        let down = parser
            .parse_mouse_event(b"\x1b[<0;1;1M")
            .ok_or("missing down after paste start")?;
        assert_eq!(down.event_type, MouseEventType::Down);
        assert_eq!(down.button, 0);
        assert_eq!((down.x, down.y), (0, 0));
        Ok(())
    }

    #[test]
    fn x10_reports_give_down_up_motion_and_scroll() -> Result<(), Box<dyn Error>> {
        let mut parser = MouseParser::new();

        let down = parser
            .parse_mouse_event(b"\x1b[M !!")
            .ok_or("missing down")?;
        assert_eq!(down.event_type, MouseEventType::Down);
        assert_eq!((down.button, down.x, down.y), (0, 0, 0));

        let up = parser.parse_mouse_event(b"\x1b[M#*%").ok_or("missing up")?;
        assert_eq!(up.event_type, MouseEventType::Up);
        assert_eq!((up.button, up.x, up.y), (0, 9, 4));

        let motion = parser
            .parse_mouse_event(b"\x1b[MC!!")
            .ok_or("missing move")?;
        assert_eq!(motion.event_type, MouseEventType::Move);
        assert_eq!((motion.button, motion.x, motion.y), (-1, 0, 0));

        let wheel = parser
            .parse_mouse_event(b"\x1b[M`!!")
            .ok_or("missing scroll")?;
        assert_eq!(wheel.event_type, MouseEventType::Scroll);
        assert_eq!(wheel.button, 0);
        assert_eq!(
            wheel.scroll.map(|s| (s.direction, s.delta)),
            Some((RawScrollDirection::Up, 1))
        );
        Ok(())
    }

    #[test]
    fn x10_motion_never_drags_and_x10_down_is_not_tracked() -> Result<(), Box<dyn Error>> {
        let mut parser = MouseParser::new();

        let down = parser
            .parse_mouse_event(b"\x1b[<0;10;5M")
            .ok_or("missing SGR down")?;
        assert_eq!(down.event_type, MouseEventType::Down);
        let motion = parser
            .parse_mouse_event(b"\x1b[M@!!")
            .ok_or("missing X10 motion")?;
        assert_eq!(motion.event_type, MouseEventType::Move);
        assert_eq!(motion.button, 0);

        let mut fresh = MouseParser::new();
        let x10_down = fresh
            .parse_mouse_event(b"\x1b[M !!")
            .ok_or("missing X10 down")?;
        assert_eq!(x10_down.event_type, MouseEventType::Down);
        let sgr_motion = fresh
            .parse_mouse_event(b"\x1b[<32;2;2M")
            .ok_or("missing SGR motion")?;
        assert_eq!(sgr_motion.event_type, MouseEventType::Move);
        assert_eq!(sgr_motion.button, 0);
        Ok(())
    }

    #[test]
    fn parse_all_returns_every_report_in_order() -> Result<(), Box<dyn Error>> {
        let mut parser = MouseParser::new();

        let events = parser.parse_all_mouse_events(b"\x1b[<0;1;1M\x1b[<0;2;2m");
        assert_eq!(events.len(), 2);
        let first = events.first().ok_or("missing first event")?;
        assert_eq!(first.event_type, MouseEventType::Down);
        assert_eq!((first.x, first.y), (0, 0));
        let second = events.get(1).ok_or("missing second event")?;
        assert_eq!(second.event_type, MouseEventType::Up);
        assert_eq!((second.x, second.y), (1, 1));
        Ok(())
    }

    #[test]
    fn parse_all_stops_at_the_first_non_mouse_unit() -> Result<(), Box<dyn Error>> {
        let mut parser = MouseParser::new();

        let events = parser.parse_all_mouse_events(b"\x1b[<0;1;1Mxyz\x1b[<0;2;2m");
        assert_eq!(events.len(), 1);
        let first = events.first().ok_or("missing first event")?;
        assert_eq!(first.event_type, MouseEventType::Down);

        assert!(
            parser.parse_all_mouse_events(b"").is_empty(),
            "expected empty, got {:?}",
            parser.parse_all_mouse_events(b"")
        );

        parser.reset();
        let partial = parser.parse_all_mouse_events(b"\x1b[<0;1;1M\x1b[<0;1");
        assert_eq!(partial.len(), 1);
        let only = partial.first().ok_or("missing complete event")?;
        assert_eq!(
            (only.event_type, only.x, only.y),
            (MouseEventType::Down, 0, 0)
        );
        Ok(())
    }

    #[test]
    fn short_x10_report_gives_none() -> Result<(), Box<dyn Error>> {
        let mut parser = MouseParser::new();

        assert_eq!(parser.parse_mouse_event(b"\x1b[M !"), None);
        assert!(
            parser.parse_all_mouse_events(b"\x1b[M !").is_empty(),
            "expected empty, got {:?}",
            parser.parse_all_mouse_events(b"\x1b[M !")
        );

        let complete = parser
            .parse_mouse_event(b"\x1b[M !!")
            .ok_or("missing complete report")?;
        assert_eq!(complete.event_type, MouseEventType::Down);
        assert_eq!((complete.x, complete.y), (0, 0));
        Ok(())
    }

    #[test]
    fn urxvt_wheel_bit_motion_drags_lowest_held_button_and_keeps_wheel_scroll()
    -> Result<(), Box<dyn Error>> {
        let mut parser = MouseParser::new();

        // Hold left button (0), then receive URxvt wheel-bit motion ESC[<96;15;8M.
        let down = parser
            .parse_mouse_event(b"\x1b[<0;10;5M")
            .ok_or("missing left down")?;
        assert_eq!(down.event_type, MouseEventType::Down);
        let drag0 = parser
            .parse_mouse_event(b"\x1b[<96;15;8M")
            .ok_or("missing urxvt motion during left drag")?;
        assert_eq!(drag0.event_type, MouseEventType::Drag);
        assert_eq!((drag0.button, drag0.x, drag0.y), (0, 14, 7));

        // Negative control: genuine wheel press 64/65 during active drag stays Scroll.
        let wheel_up = parser
            .parse_mouse_event(b"\x1b[<64;15;8M")
            .ok_or("missing wheel up during drag")?;
        assert_eq!(wheel_up.event_type, MouseEventType::Scroll);
        assert_eq!(
            wheel_up.scroll.map(|s| s.direction),
            Some(RawScrollDirection::Up)
        );
        let wheel_down = parser
            .parse_mouse_event(b"\x1b[<65;15;8M")
            .ok_or("missing wheel down during drag")?;
        assert_eq!(wheel_down.event_type, MouseEventType::Scroll);
        assert_eq!(
            wheel_down.scroll.map(|s| s.direction),
            Some(RawScrollDirection::Down)
        );

        // Release left, hold right (2) and middle (1): lowest held button is 1.
        let _ = parser.parse_mouse_event(b"\x1b[<0;15;8m");
        let _ = parser.parse_mouse_event(b"\x1b[<2;15;8M");
        let _ = parser.parse_mouse_event(b"\x1b[<1;15;8M");
        let drag1 = parser
            .parse_mouse_event(b"\x1b[<97;18;9M")
            .ok_or("missing urxvt motion with buttons 1+2 held")?;
        assert_eq!(drag1.event_type, MouseEventType::Drag);
        assert_eq!((drag1.button, drag1.x, drag1.y), (1, 17, 8));

        // Release all buttons: wheel-bit motion becomes plain Move.
        let _ = parser.parse_mouse_event(b"\x1b[<1;18;9m");
        let _ = parser.parse_mouse_event(b"\x1b[<2;18;9m");
        let mv = parser
            .parse_mouse_event(b"\x1b[<96;20;10M")
            .ok_or("missing urxvt motion after release")?;
        assert_eq!(mv.event_type, MouseEventType::Move);
        assert_eq!((mv.x, mv.y), (19, 9));
        Ok(())
    }
}
