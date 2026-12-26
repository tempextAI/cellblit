//! Upstream opentui key name tables.
//!
//! Both tables are copied from `parse.keypress.ts` in `src/lib/` of
//! `anomalyco/opentui` (core), in upstream order and with upstream repeats:
//!
//! - [`NON_ALPHANUMERIC_KEYS`] is upstream `nonAlphanumericKeys` (line 125):
//!   the 95 values of the `keyName` table (lines 9-123) in source order, then
//!   `backspace`.
//! - [`TERMINAL_NAMED_SINGLE_STROKE_KEYS`] is upstream
//!   `terminalNamedSingleStrokeKeys` (lines 127-129): `return`, `linefeed`,
//!   `tab`, `escape`, `space`, then `nonAlphanumericKeys`, then
//!   `kittyNamedSingleStrokeKeys` (`parse.keypress-kitty.ts` line 139), with
//!   each name kept only at its first place.

/// Upstream `nonAlphanumericKeys`: the values of the `keyName` table in
/// source order, repeats included, then `backspace`.
pub const NON_ALPHANUMERIC_KEYS: [&str; 96] = [
    "f1",
    "f2",
    "f3",
    "f4",
    "f1",
    "f2",
    "f3",
    "f4",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
    "f12",
    "menu",
    "clear",
    "up",
    "down",
    "right",
    "left",
    "clear",
    "end",
    "home",
    "f1",
    "f2",
    "f4",
    "up",
    "down",
    "right",
    "left",
    "clear",
    "end",
    "home",
    "return",
    "*",
    "+",
    ",",
    "-",
    ".",
    "/",
    "0",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
    "=",
    "home",
    "insert",
    "delete",
    "end",
    "pageup",
    "pagedown",
    "pageup",
    "pagedown",
    "home",
    "end",
    "up",
    "down",
    "right",
    "left",
    "clear",
    "right",
    "left",
    "up",
    "down",
    "insert",
    "delete",
    "pageup",
    "pagedown",
    "home",
    "end",
    "up",
    "down",
    "right",
    "left",
    "clear",
    "insert",
    "delete",
    "pageup",
    "pagedown",
    "home",
    "end",
    "tab",
    "backspace",
];

/// Upstream `terminalNamedSingleStrokeKeys`: the names that one key stroke
/// produces, each once, in upstream first-seen order.
pub const TERMINAL_NAMED_SINGLE_STROKE_KEYS: [&str; 130] = [
    "return",
    "linefeed",
    "tab",
    "escape",
    "space",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
    "f12",
    "menu",
    "clear",
    "up",
    "down",
    "right",
    "left",
    "end",
    "home",
    "*",
    "+",
    ",",
    "-",
    ".",
    "/",
    "0",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
    "=",
    "insert",
    "delete",
    "pageup",
    "pagedown",
    "backspace",
    "capslock",
    "scrolllock",
    "numlock",
    "printscreen",
    "pause",
    "f13",
    "f14",
    "f15",
    "f16",
    "f17",
    "f18",
    "f19",
    "f20",
    "f21",
    "f22",
    "f23",
    "f24",
    "f25",
    "f26",
    "f27",
    "f28",
    "f29",
    "f30",
    "f31",
    "f32",
    "f33",
    "f34",
    "f35",
    "kp0",
    "kp1",
    "kp2",
    "kp3",
    "kp4",
    "kp5",
    "kp6",
    "kp7",
    "kp8",
    "kp9",
    "kpdecimal",
    "kpdivide",
    "kpmultiply",
    "kpminus",
    "kpplus",
    "kpenter",
    "kpequal",
    "kpseparator",
    "kpleft",
    "kpright",
    "kpup",
    "kpdown",
    "kppageup",
    "kppagedown",
    "kphome",
    "kpend",
    "kpinsert",
    "kpdelete",
    "mediaplay",
    "mediapause",
    "mediaplaypause",
    "mediareverse",
    "mediastop",
    "mediafastforward",
    "mediarewind",
    "medianext",
    "mediaprev",
    "mediarecord",
    "volumedown",
    "volumeup",
    "mute",
    "leftshift",
    "leftctrl",
    "leftalt",
    "leftsuper",
    "lefthyper",
    "leftmeta",
    "rightshift",
    "rightctrl",
    "rightalt",
    "rightsuper",
    "righthyper",
    "rightmeta",
    "iso_level3_shift",
    "iso_level5_shift",
];

#[cfg(test)]
mod tests {
    use super::{NON_ALPHANUMERIC_KEYS, TERMINAL_NAMED_SINGLE_STROKE_KEYS};
    use crate::input::{Event, InputParser};
    use std::collections::HashSet;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn tables_have_upstream_lengths_and_single_stroke_names_are_distinct() -> TestResult {
        assert_eq!(NON_ALPHANUMERIC_KEYS.len(), 96);
        assert_eq!(TERMINAL_NAMED_SINGLE_STROKE_KEYS.len(), 130);
        let distinct: HashSet<&str> = TERMINAL_NAMED_SINGLE_STROKE_KEYS.iter().copied().collect();
        assert_eq!(distinct.len(), 130);
        Ok(())
    }

    #[test]
    fn non_alphanumeric_keys_keep_upstream_order_and_repeats() -> TestResult {
        let f1_positions: Vec<usize> = NON_ALPHANUMERIC_KEYS
            .iter()
            .enumerate()
            .filter(|(_, name)| **name == "f1")
            .map(|(index, _)| index)
            .collect();
        assert_eq!(f1_positions, [0, 4, 8, 30]);
        assert_eq!(NON_ALPHANUMERIC_KEYS.get(94), Some(&"tab"));
        assert_eq!(NON_ALPHANUMERIC_KEYS.get(95), Some(&"backspace"));
        Ok(())
    }

    #[test]
    fn single_stroke_keys_start_with_upstream_head_and_hold_kitty_names() -> TestResult {
        let head = TERMINAL_NAMED_SINGLE_STROKE_KEYS
            .get(..5)
            .ok_or("table shorter than five")?;
        assert_eq!(head, ["return", "linefeed", "tab", "escape", "space"]);
        for name in ["capslock", "kp0", "iso_level5_shift", "f35"] {
            assert!(
                TERMINAL_NAMED_SINGLE_STROKE_KEYS.contains(&name),
                "missing {name}"
            );
        }
        for name in ["a", "ctrl"] {
            assert!(
                !TERMINAL_NAMED_SINGLE_STROKE_KEYS.contains(&name),
                "unexpected {name}"
            );
        }
        Ok(())
    }

    #[test]
    fn parsed_key_names_are_single_stroke_names() -> TestResult {
        let cases: [(&[u8], &str); 6] = [
            (b"\x1b[A", "up"),
            (b"\x1b[3~", "delete"),
            (b"\x1bOP", "f1"),
            (b"\t", "tab"),
            (b"\r", "return"),
            (b"\x7f", "backspace"),
        ];
        for (bytes, expected) in cases {
            let mut parser = InputParser::new();
            let (event, used) = parser.parse(bytes)?;
            assert_eq!(used, bytes.len(), "bytes {bytes:?}");
            let Event::Key(key) = event else {
                return Err(format!("bytes {bytes:?} gave {event:?}").into());
            };
            let name = key.name();
            assert_eq!(name, expected, "bytes {bytes:?}");
            assert!(
                TERMINAL_NAMED_SINGLE_STROKE_KEYS.contains(&name.as_str()),
                "{name} is not a single-stroke name"
            );
        }
        Ok(())
    }
}
