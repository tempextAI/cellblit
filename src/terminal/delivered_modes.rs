//! Terminal mode switches accepted by the writer (upstream PR #2261).
//!
//! The stdout thread applies the accepted prefix of each control packet.
//! When it drops queued output, cleanup restores modes from this state.
//! If real stdout detaches during a write or flush, the last operation can
//! still complete. Mode restoration is best-effort in that case.

use super::MouseTrackingLevel;

/// Mode state of the terminal on the far side of the writer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeliveredModes {
    pub(crate) alt_screen: bool,
    pub(crate) kitty_keyboard: u32,
    /// DECSET 1000 (button reports).
    pub(crate) mouse_buttons: bool,
    /// DECSET 1003 (all motion reports).
    pub(crate) mouse_any_motion: bool,
    pub(crate) focus_reporting: bool,
    pub(crate) color_scheme_updates: bool,
    pub(crate) modify_other_keys: bool,
    pub(crate) unicode_grapheme: bool,
    /// A mode 2027 set or reset reached the terminal.
    pub(crate) unicode_grapheme_touched: bool,
}

impl DeliveredModes {
    /// The mouse tracking level the delivered DECSET 1000/1003 state means.
    pub(crate) const fn mouse_tracking(&self) -> MouseTrackingLevel {
        if self.mouse_any_motion {
            MouseTrackingLevel::AllEvents
        } else if self.mouse_buttons {
            MouseTrackingLevel::ClicksOnly
        } else {
            MouseTrackingLevel::Off
        }
    }

    /// Record the mode switches in `bytes`, which reached the terminal.
    ///
    /// Recognizes `CSI ? Pm h` / `CSI ? Pm l` for modes 1049, 1000, 1003,
    /// 1004, 2027 and 2031, `CSI > flags u` (Kitty keyboard push),
    /// `CSI < u` (Kitty keyboard pop), and `CSI > 4 ; level m` /
    /// `CSI > 4 m` (modifyOtherKeys). Sequences with intermediate bytes,
    /// such as the DECRQM query `CSI ? 2027 $ p`, change nothing.
    pub(crate) fn apply(&mut self, bytes: &[u8]) {
        let mut index = 0;
        while index + 2 < bytes.len() {
            if bytes[index] != 0x1b || bytes[index + 1] != b'[' {
                index += 1;
                continue;
            }
            let prefix = bytes[index + 2];
            let start = if matches!(prefix, b'?' | b'>' | b'<') {
                index + 3
            } else {
                index + 2
            };
            let Some((params, final_byte, end)) = parse_csi(bytes, start) else {
                index += 2;
                continue;
            };
            self.apply_csi(prefix, &params, final_byte);
            index = end;
        }
    }

    fn apply_csi(&mut self, prefix: u8, params: &Params, final_byte: u8) {
        match (prefix, final_byte) {
            (b'?', b'h' | b'l') => {
                let on = final_byte == b'h';
                for &mode in params.values() {
                    match mode {
                        1049 => self.alt_screen = on,
                        1000 => self.mouse_buttons = on,
                        1003 => self.mouse_any_motion = on,
                        1004 => self.focus_reporting = on,
                        2031 => self.color_scheme_updates = on,
                        2027 => {
                            self.unicode_grapheme = on;
                            self.unicode_grapheme_touched = true;
                        }
                        _ => {}
                    }
                }
            }
            (b'>', b'u') => self.kitty_keyboard = params.get(0).unwrap_or(0),
            (b'<', b'u') => self.kitty_keyboard = 0,
            (b'>', b'm') if params.get(0) == Some(4) => {
                self.modify_other_keys = params.get(1).unwrap_or(0) > 0;
            }
            _ => {}
        }
    }
}

/// Up to four numeric CSI parameters; more are ignored.
#[derive(Default)]
struct Params {
    values: [u32; 4],
    len: usize,
}

impl Params {
    fn values(&self) -> &[u32] {
        &self.values[..self.len]
    }

    fn get(&self, index: usize) -> Option<u32> {
        self.values().get(index).copied()
    }
}

/// Parse `digits (';' digits)*` then a final byte starting at `start`.
/// Returns `None` for an intermediate byte or a sequence cut short.
fn parse_csi(bytes: &[u8], start: usize) -> Option<(Params, u8, usize)> {
    let mut params = Params::default();
    let mut current: Option<u32> = None;
    let mut index = start;
    while let Some(&byte) = bytes.get(index) {
        match byte {
            b'0'..=b'9' => {
                let digit = u32::from(byte - b'0');
                current = Some(
                    current
                        .unwrap_or(0)
                        .saturating_mul(10)
                        .saturating_add(digit),
                );
            }
            b';' => {
                if params.len < params.values.len() {
                    params.values[params.len] = current.unwrap_or(0);
                    params.len += 1;
                }
                current = None;
            }
            0x40..=0x7e => {
                if let Some(value) = current
                    && params.len < params.values.len()
                {
                    params.values[params.len] = value;
                    params.len += 1;
                }
                return Some((params, byte, index + 1));
            }
            _ => return None,
        }
        index += 1;
    }
    None
}
