use super::{
    ColorInput, ColorIntent, ColorParseError, IndexedColorRangeError, Rgba, TerminalColors,
    ThemedColor, ansi256_index_to_rgb, hex_to_rgb, hsv_to_rgb, normalize_indexed_color_index,
    parse_color, parse_color_input, rgb_to_hex,
};
use std::sync::{Arc, Mutex};

#[test]
fn plain_themed_color_carries_no_intent() {
    // A plain colour is the truecolour case: a consumer's quantiser leaves
    // it alone only when it can tell it has no palette provenance, so the
    // tag must be None, not a default variant.
    let c = ThemedColor::plain(Rgba::from_rgb_u8(10, 20, 30));
    assert_eq!(c.intent(), None);
    assert_eq!(c.color(), Rgba::from_rgb_u8(10, 20, 30));
    assert_eq!(ThemedColor::from(Rgba::WHITE).intent(), None);
}

#[test]
fn indexed_themed_color_carries_its_index() {
    // The index is the point: an indexed colour must emit indexed SGR
    // (ESC[38;5;n m), which is impossible unless the slot number survives
    // on the value. Losing it would silently downgrade indexed colours to
    // truecolour.
    let c = ThemedColor::from_index(9, Rgba::RED);
    assert_eq!(c.intent(), Some(ColorIntent::Indexed(9)));
    assert_eq!(
        c.color(),
        Rgba::RED,
        "the resolved truecolour fallback is kept too"
    );
}

#[test]
fn default_foreground_and_background_are_tagged_default() {
    // A quantiser leaves a default-intent colour untouched so it renders as
    // the terminal's own default rather than a re-quantised approximation.
    let fg = ThemedColor::default_foreground(Rgba::WHITE);
    let bg = ThemedColor::default_background(Rgba::BLACK);
    assert_eq!(fg.intent(), Some(ColorIntent::Default));
    assert_eq!(bg.intent(), Some(ColorIntent::Default));
}

#[test]
fn indexed_palette_stamps_each_slot_with_its_index() {
    // The walk that binds a terminal's palette must tag slot i with index i,
    // or an indexed colour would emit the wrong SGR number.
    let colors = TerminalColors {
        palette: vec![
            Some(Rgba::from_rgb_u8(1, 1, 1)),
            Some(Rgba::from_rgb_u8(2, 2, 2)),
        ],
        default_background: None,
        default_foreground: None,
    };
    let walked = colors.indexed_palette(2);
    assert_eq!(walked.len(), 2);
    assert_eq!(walked[0].intent(), Some(ColorIntent::Indexed(0)));
    assert_eq!(walked[1].intent(), Some(ColorIntent::Indexed(1)));
    assert_eq!(walked[0].color(), Rgba::from_rgb_u8(1, 1, 1));
}

#[test]
fn indexed_palette_fills_absent_slots_from_the_standard_256_palette() {
    // A short or gappy palette must still yield a colour for every index the
    // consumer asks for, so a missing slot falls back to the standard value
    // rather than dropping the slot (which would misalign every index after
    // it).
    let colors = TerminalColors {
        palette: vec![Some(Rgba::from_rgb_u8(1, 1, 1))], // only slot 0 provided
        ..TerminalColors::default()
    };
    let walked = colors.indexed_palette(3);
    assert_eq!(walked.len(), 3);
    assert_eq!(walked[0].color(), Rgba::from_rgb_u8(1, 1, 1));
    assert_eq!(walked[1].color(), Rgba::from_256_color(1));
    assert_eq!(walked[2].color(), Rgba::from_256_color(2));
    assert_eq!(walked[2].intent(), Some(ColorIntent::Indexed(2)));
}

#[test]
fn indexed_palette_caps_size_at_the_index_space() {
    // An index is a u8, so asking for more than 256 slots cannot produce a
    // 257th index; the walk caps rather than wrapping or panicking.
    let colors = TerminalColors::default();
    assert_eq!(colors.indexed_palette(1000).len(), 256);
}

#[derive(Clone, Default)]
struct TraceCapture(Arc<Mutex<Vec<u8>>>);

struct TraceWriter(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for TraceWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| std::io::Error::other("trace capture lock poisoned"))?
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for TraceCapture {
    type Writer = TraceWriter;

    fn make_writer(&'a self) -> Self::Writer {
        TraceWriter(Arc::clone(&self.0))
    }
}

/// Colours must be declarable in const context and a literal must agree
/// with the runtime parser.
#[test]
fn const_colour_constructors_agree_with_from_hex() -> Result<(), &'static str> {
    const INK: Rgba = Rgba::from_rgb_hex(0x0D1117);
    const HALF: Rgba = Rgba::from_rgba_u8(255, 0, 0, 128);
    let parsed = Rgba::from_hex("#0D1117").ok_or("valid hex literal should parse")?;
    assert_eq!(INK.to_bits(), parsed.to_bits());
    assert_eq!(INK.to_bits(), Rgba::from(0x0D1117u32).to_bits());
    assert_eq!(HALF.to_bits(), Rgba::from_rgba_u8(255, 0, 0, 128).to_bits());
    assert_eq!(INK.to_rgba_u8(), (0x0D, 0x11, 0x17, 255));
    assert_eq!(HALF.to_rgba_u8(), (255, 0, 0, 128));
    // Bits above the low 24 are ignored.
    assert_eq!(Rgba::from_rgb_hex(0xFF0D1117).to_bits(), INK.to_bits());
    Ok(())
}

#[test]
fn test_from_hex() {
    assert_eq!(Rgba::from_hex("#FF0000"), Some(Rgba::RED));
    assert_eq!(Rgba::from_hex("00FF00"), Some(Rgba::GREEN));
    assert_eq!(Rgba::from_hex("#00F"), Some(Rgba::BLUE));
    assert_eq!(
        Rgba::from_hex("#0F08"),
        Some(Rgba::from_rgba_u8(0, 255, 0, 136))
    );
    assert_eq!(Rgba::from_hex("#000000FF"), Some(Rgba::BLACK));
}

#[test]
fn js_values_constructor_clamps_quantizes_and_zeros_non_finite_channels() {
    assert_eq!(
        Rgba::from_values_js(0.5, -1.0, 2.0, 0.25),
        Rgba::from_rgba_u8(128, 0, 255, 64)
    );
    assert_eq!(
        Rgba::from_values_js(f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1.0),
        Rgba::from_rgba_u8(0, 0, 0, 255)
    );
}

#[test]
fn js_hex_constructor_accepts_all_widths_and_falls_back_to_magenta() {
    assert_eq!(Rgba::from_hex_js("#f00"), Rgba::RED);
    assert_eq!(
        Rgba::from_hex_js("#0f08"),
        Rgba::from_rgba_u8(0, 255, 0, 136)
    );
    assert_eq!(
        Rgba::from_hex_js("112233"),
        Rgba::from_rgb_u8(0x11, 0x22, 0x33)
    );
    assert_eq!(
        Rgba::from_hex_js("11223344"),
        Rgba::from_rgba_u8(0x11, 0x22, 0x33, 0x44)
    );

    let magenta = Rgba::from_rgb_u8(255, 0, 255);
    for invalid in ["", "#", "#12", "##ff00ff", "#ggg", "日本語"] {
        assert_eq!(Rgba::from_hex_js(invalid), magenta, "input: {invalid:?}");
        assert_eq!(
            Rgba::from_hex(invalid),
            None,
            "the native fallible constructor must stay unchanged"
        );
    }
}

#[test]
fn js_hex_constructor_warns_through_the_configured_subscriber() -> Result<(), &'static str> {
    let capture = TraceCapture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(capture.clone())
        .with_ansi(false)
        .without_time()
        .with_target(false)
        .finish();
    let dispatch = tracing::Dispatch::new(subscriber);

    // tracing caches each callsite's interest once per process. While this
    // dispatcher is the only one registered, the first thread to reach the
    // warning computes that cache from its own default dispatcher, so a
    // parallel test thread without a subscriber caches "never" and the
    // warnings below are dropped. Make sure the warning's callsite is
    // registered (it is unreachable until a dispatcher raises the maximum
    // level from OFF), then rebuild the cache with this dispatcher current.
    // This call runs outside the capture, so it adds nothing to `output`.
    assert_eq!(Rgba::from_hex_js("#"), Rgba::from_rgb_u8(255, 0, 255));
    tracing::dispatcher::with_default(&dispatch, || {
        tracing::callsite::rebuild_interest_cache();
        assert_eq!(Rgba::from_hex_js("#ggg"), Rgba::from_rgb_u8(255, 0, 255));
        assert_eq!(
            Rgba::from_hex_js("\x1b]8;;unsafe\x07\n"),
            Rgba::from_rgb_u8(255, 0, 255)
        );
        assert_eq!(
            Rgba::from_hex_js(&"x".repeat(1024)),
            Rgba::from_rgb_u8(255, 0, 255)
        );
    });

    let bytes = capture
        .0
        .lock()
        .map_err(|_| "trace capture lock poisoned")?
        .clone();
    let output = String::from_utf8(bytes).map_err(|_| "tracing output was not valid UTF-8")?;
    assert_eq!(
        output
            .matches("invalid hex color; defaulting to magenta")
            .count(),
        3
    );
    assert!(output.contains("gggggg"));
    assert!(output.contains("\\u{1b}"));
    assert!(output.contains("\\n"));
    assert!(output.contains("..."));
    assert!(
        !output.contains('\x1b'),
        "caller-supplied controls must be escaped before logging"
    );
    assert!(output.len() < 1_000, "diagnostic input must stay bounded");
    Ok(())
}

#[test]
fn test_opentui_color_compat_helpers() {
    assert_eq!(parse_color("transparent"), Rgba::TRANSPARENT);
    assert_eq!(parse_color("lime"), Rgba::from_rgb_u8(0, 255, 0));
    assert_eq!(parse_color("#abc"), Rgba::from_rgb_u8(0xAA, 0xBB, 0xCC));
    assert_eq!(
        parse_color("#abcd"),
        Rgba::from_rgba_u8(0xAA, 0xBB, 0xCC, 0xDD)
    );
    assert_eq!(parse_color("not-a-color"), Rgba::from_rgb_u8(255, 0, 255));

    assert_eq!(
        rgb_to_hex(Rgba::from_rgba_u8(0xAA, 0xBB, 0xCC, 0x80)),
        "#aabbcc80"
    );
    assert_eq!(rgb_to_hex(hsv_to_rgb(0.0, 1.0, 1.0)), "#ff0000");
    assert_eq!(Rgba::from("#000028"), Rgba::from_rgb_u8(0, 0, 0x28));
}

#[test]
fn test_blend_over() {
    // Opaque over anything = opaque
    let result = Rgba::RED.blend_over(Rgba::BLUE);
    assert_eq!(result, Rgba::RED);

    // Transparent over anything = that thing
    let result = Rgba::TRANSPARENT.blend_over(Rgba::GREEN);
    assert_eq!(result, Rgba::GREEN);

    // 50% alpha blend: half_red over blue
    // Standard Porter-Duff "over": result = src*src_a + dst*dst_a*(1-src_a) / out_a
    // out_a = 0.5 + 1.0*0.5 = 1.0
    // out_r = (1.0*0.5 + 0.0*1.0*0.5) / 1.0 = 0.5
    // out_b = (0.0*0.5 + 1.0*1.0*0.5) / 1.0 = 0.5
    let half_red = Rgba::RED.with_alpha(0.5);
    let result = half_red.blend_over(Rgba::BLUE);
    assert!((result.r - 0.5).abs() < 0.01);
    assert!((result.b - 0.5).abs() < 0.01);
}

#[test]
fn test_to_rgb_u8() {
    assert_eq!(Rgba::RED.to_rgb_u8(), (255, 0, 0));
    assert_eq!(Rgba::WHITE.to_rgb_u8(), (255, 255, 255));
    assert_eq!(Rgba::BLACK.to_rgb_u8(), (0, 0, 0));
}

#[test]
fn test_display() {
    assert_eq!(format!("{}", Rgba::RED), "#FF0000");
    // 0.5 * 255 = 127.5, rounds to 128 = 0x80
    assert_eq!(format!("{}", Rgba::BLACK.with_alpha(0.5)), "#00000080");
}

#[test]
fn test_display_matches_to_rgb_u8() {
    // Verify Display and to_rgb_u8 produce consistent values
    let test_colors = [
        Rgba::RED,
        Rgba::GREEN,
        Rgba::BLUE,
        Rgba::WHITE,
        Rgba::BLACK,
        Rgba::new(0.5, 0.5, 0.5, 1.0),     // Gray 50%
        Rgba::new(0.25, 0.75, 0.125, 1.0), // Arbitrary values
    ];

    for color in test_colors {
        let display_str = format!("{color}");
        let (r, g, b) = color.to_rgb_u8();
        let expected = format!("#{r:02X}{g:02X}{b:02X}");
        assert_eq!(
            display_str, expected,
            "Display and to_rgb_u8 should produce same hex for {color:?}"
        );
    }
}

#[test]
fn test_from_hsv() {
    // Pure red at hue 0
    let red = Rgba::from_hsv(0.0, 1.0, 1.0);
    assert!((red.r - 1.0).abs() < 0.01);
    assert!(red.g < 0.01);
    assert!(red.b < 0.01);

    // Pure green at hue 120
    let green = Rgba::from_hsv(120.0, 1.0, 1.0);
    assert!(green.r < 0.01);
    assert!((green.g - 1.0).abs() < 0.01);
    assert!(green.b < 0.01);

    // Pure blue at hue 240
    let blue = Rgba::from_hsv(240.0, 1.0, 1.0);
    assert!(blue.r < 0.01);
    assert!(blue.g < 0.01);
    assert!((blue.b - 1.0).abs() < 0.01);

    // Negative hue should wrap around: -60 degrees = 300 degrees (magenta-ish)
    let neg_hue = Rgba::from_hsv(-60.0, 1.0, 1.0);
    let pos_hue = Rgba::from_hsv(300.0, 1.0, 1.0);
    assert!((neg_hue.r - pos_hue.r).abs() < 0.01);
    assert!((neg_hue.g - pos_hue.g).abs() < 0.01);
    assert!((neg_hue.b - pos_hue.b).abs() < 0.01);

    // Hue > 360 should wrap around: 420 degrees = 60 degrees (yellow)
    let large_hue = Rgba::from_hsv(420.0, 1.0, 1.0);
    let normal_hue = Rgba::from_hsv(60.0, 1.0, 1.0);
    assert!((large_hue.r - normal_hue.r).abs() < 0.01);
    assert!((large_hue.g - normal_hue.g).abs() < 0.01);
    assert!((large_hue.b - normal_hue.b).abs() < 0.01);

    // Gray (saturation 0)
    let gray = Rgba::from_hsv(0.0, 0.0, 0.5);
    assert!((gray.r - 0.5).abs() < 0.01);
    assert!((gray.g - 0.5).abs() < 0.01);
    assert!((gray.b - 0.5).abs() < 0.01);
}

#[test]
fn test_to_256_color() {
    // Pure primaries map to their exact 6x6x6 cube corners (indices 16..=231).
    let red_idx = Rgba::RED.to_256_color();
    assert_eq!(red_idx, 196);
    assert_eq!(Rgba::GREEN.to_256_color(), 46);
    assert_eq!(Rgba::BLUE.to_256_color(), 21);
    assert_eq!(Rgba::BLACK.to_256_color(), 16);
    assert_eq!(Rgba::WHITE.to_256_color(), 231);

    // Mid-gray (128, 128, 128) lands on grayscale ramp slot 244 (8 + 12 * 10).
    let gray = Rgba::from_rgb_u8(128, 128, 128);
    let gray_idx = gray.to_256_color();
    assert_eq!(gray_idx, 244);
    assert_ne!(red_idx, gray_idx);
}

#[test]
fn test_to_16_color() {
    // Red
    let red_idx = Rgba::RED.to_16_color();
    assert!(red_idx == 1 || red_idx == 9); // Red or bright red

    // White
    let white_idx = Rgba::WHITE.to_16_color();
    assert!(white_idx == 7 || white_idx == 15); // White or bright white

    // Black
    let black_idx = Rgba::BLACK.to_16_color();
    assert_eq!(black_idx, 0);
}

#[test]
fn test_from_256_color_roundtrip() {
    // Standard colors
    let red = Rgba::from_256_color(9); // Bright red
    assert_eq!(red.to_rgb_u8(), (255, 0, 0));

    // Grayscale
    let gray = Rgba::from_256_color(240);
    let (r, g, b) = gray.to_rgb_u8();
    assert_eq!(r, g);
    assert_eq!(g, b);
}

#[test]
fn normalize_indexed_color_index_accepts_full_byte_range_and_rejects_out_of_range() {
    for index in 0..=255i64 {
        let expected = u8::try_from(index);
        assert_eq!(
            normalize_indexed_color_index(index),
            expected.map_err(|_| IndexedColorRangeError { index })
        );
    }

    for invalid in [i64::MIN, -2, -1, 256, 257, i64::MAX] {
        let err = normalize_indexed_color_index(invalid);
        assert_eq!(err, Err(IndexedColorRangeError { index: invalid }));
        if let Err(range_err) = err {
            let expected_msg =
                format!("Indexed color must be an integer in the range 0..255, got {invalid}");
            assert_eq!(range_err.to_string(), expected_msg);
            let dyn_err: &dyn std::error::Error = &range_err;
            assert_eq!(dyn_err.to_string(), expected_msg);
        }
    }
}

#[test]
fn ansi256_index_to_rgb_matches_standard_palette_and_rejects_out_of_range() {
    const ANSI_16: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (128, 0, 0),
        (0, 128, 0),
        (128, 128, 0),
        (0, 0, 128),
        (128, 0, 128),
        (0, 128, 128),
        (192, 192, 192),
        (128, 128, 128),
        (255, 0, 0),
        (0, 255, 0),
        (255, 255, 0),
        (0, 0, 255),
        (255, 0, 255),
        (0, 255, 255),
        (255, 255, 255),
    ];
    const CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];

    for (index, &expected) in ANSI_16.iter().enumerate() {
        assert_eq!(ansi256_index_to_rgb(index as i64), Ok(expected));
    }
    for index in 16..=231u8 {
        let offset = usize::from(index - 16);
        let expected = (
            CUBE_LEVELS[(offset / 36) % 6],
            CUBE_LEVELS[(offset / 6) % 6],
            CUBE_LEVELS[offset % 6],
        );
        assert_eq!(ansi256_index_to_rgb(i64::from(index)), Ok(expected));
        assert_eq!(
            ansi256_index_to_rgb(i64::from(index)),
            Ok(Rgba::from_256_color(index).to_rgb_u8())
        );
    }
    for index in 232..=255u8 {
        let gray = 8 + (index - 232) * 10;
        assert_eq!(
            ansi256_index_to_rgb(i64::from(index)),
            Ok((gray, gray, gray))
        );
    }

    // Negative control: out-of-range indices return IndexedColorRangeError with upstream text.
    for invalid in [i64::MIN, -2, -1, 256, 257, i64::MAX] {
        let result = ansi256_index_to_rgb(invalid);
        assert_eq!(result, Err(IndexedColorRangeError { index: invalid }));
        if let Err(range_err) = result {
            assert_eq!(
                range_err.to_string(),
                format!("Indexed color must be an integer in the range 0..255, got {invalid}")
            );
        }
    }
}

#[test]
fn from_hsv_js_matches_upstream_sectors_and_negative_controls() {
    // Primary sectors 0..=5 and multiples of 360.
    let cases = [
        (0.0, 1.0, 1.0, (255, 0, 0, 255)),
        (30.0, 1.0, 1.0, (255, 128, 0, 255)),
        (60.0, 1.0, 1.0, (255, 255, 0, 255)),
        (120.0, 1.0, 1.0, (0, 255, 0, 255)),
        (180.0, 1.0, 1.0, (0, 255, 255, 255)),
        (240.0, 1.0, 1.0, (0, 0, 255, 255)),
        (300.0, 1.0, 1.0, (255, 0, 255, 255)),
        (360.0, 1.0, 1.0, (255, 0, 0, 255)),
        (420.0, 1.0, 1.0, (255, 255, 0, 255)),
        (0.0, 0.0, 0.5, (128, 128, 128, 255)),
        (120.0, 1.0, 0.0, (0, 0, 0, 255)),
        // floor(-360 / 60) % 6 == -0.0, which matches upstream `case 0`.
        (-360.0, 1.0, 1.0, (255, 0, 0, 255)),
        (-359.0, 1.0, 1.0, (255, 4, 0, 255)),
        // Out-of-range saturation/value pass through from_values_js clamping.
        (0.0, 1.0, 2.0, (255, 0, 0, 255)),
        (0.0, f64::NAN, 1.0, (255, 0, 0, 255)),
    ];

    for (h, s, v, expected) in cases {
        let actual = Rgba::from_hsv_js(h, s, v);
        assert_eq!(
            actual,
            Rgba::from_rgba_u8(expected.0, expected.1, expected.2, expected.3),
            "from_hsv_js({h}, {s}, {v})"
        );
    }

    // Negative controls: negative sectors (-1..-5) and non-finite hues return opaque black,
    // unlike Rgba::from_hsv which wraps negative hues.
    for invalid_hue in [
        -1.0,
        -60.0,
        -180.0,
        -300.0,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        assert_eq!(
            Rgba::from_hsv_js(invalid_hue, 1.0, 1.0),
            Rgba::BLACK,
            "from_hsv_js({invalid_hue}, 1.0, 1.0) should return opaque black"
        );
    }
    assert_ne!(
        Rgba::from_hsv_js(-60.0, 1.0, 1.0),
        Rgba::from_hsv(-60.0, 1.0, 1.0),
        "from_hsv_js must not wrap negative sector -1 like from_hsv"
    );
}

#[test]
fn to_string_js_formats_two_decimal_channels_and_preserves_display() {
    assert_eq!(
        Rgba::from_rgba_u8(255, 128, 0, 255).to_string_js(),
        "rgba(1.00, 0.50, 0.00, 1.00)"
    );
    assert_eq!(
        Rgba::TRANSPARENT.to_string_js(),
        "rgba(0.00, 0.00, 0.00, 0.00)"
    );
    assert_eq!(
        Rgba::from_rgba_u8(1, 127, 254, 64).to_string_js(),
        "rgba(0.00, 0.50, 1.00, 0.25)"
    );
    assert_eq!(
        Rgba::new(2.0, -1.0, 0.5, 1.5).to_string_js(),
        "rgba(1.00, 0.00, 0.50, 1.00)"
    );

    for byte in 0..=255u8 {
        let formatted = Rgba::from_rgba_u8(byte, byte, byte, 255).to_string_js();
        let expected_channel = format!("{:.2}", f64::from(byte) / 255.0);
        assert_eq!(
            formatted,
            format!("rgba({expected_channel}, {expected_channel}, {expected_channel}, 1.00)")
        );
    }

    // Negative control: Display keeps hex formatting, distinct from to_string_js.
    assert_eq!(format!("{}", Rgba::RED), "#FF0000");
    assert_ne!(format!("{}", Rgba::RED), Rgba::RED.to_string_js());
}

#[test]
fn themed_color_slot_reports_index_and_zero_for_non_indexed() {
    assert_eq!(ThemedColor::from_index(0, Rgba::BLACK).slot(), 0);
    assert_eq!(ThemedColor::from_index(196, Rgba::RED).slot(), 196);
    assert_eq!(ThemedColor::from_index(255, Rgba::WHITE).slot(), 255);

    // Negative controls: plain and default colors report slot 0.
    assert_eq!(ThemedColor::plain(Rgba::RED).slot(), 0);
    assert_eq!(ThemedColor::default_foreground(Rgba::WHITE).slot(), 0);
    assert_eq!(ThemedColor::default_background(Rgba::BLACK).slot(), 0);
}

#[test]
fn hex_to_rgb_and_parse_color_input_match_upstream_contracts() {
    assert_eq!(hex_to_rgb("#f00"), Rgba::RED);
    assert_eq!(hex_to_rgb("#0f08"), Rgba::from_rgba_u8(0, 255, 0, 136));
    assert_eq!(hex_to_rgb("112233"), Rgba::from_rgb_u8(0x11, 0x22, 0x33));
    assert_eq!(
        hex_to_rgb("11223344"),
        Rgba::from_rgba_u8(0x11, 0x22, 0x33, 0x44)
    );

    // Negative control: malformed hex falls back to magenta while Rgba::from_hex returns None.
    let magenta = Rgba::from_rgb_u8(255, 0, 255);
    for invalid in ["", "#", "#12", "#ggg", "not-hex"] {
        assert_eq!(hex_to_rgb(invalid), magenta);
        assert_eq!(Rgba::from_hex(invalid), None);
    }

    assert_eq!(
        parse_color_input(&ColorInput::from("transparent")),
        Ok(Rgba::TRANSPARENT)
    );
    assert_eq!(
        parse_color_input(&ColorInput::from("Orange")),
        Ok(Rgba::from_rgb_u8(0xFF, 0xA5, 0x00))
    );
    assert_eq!(
        parse_color_input(&ColorInput::from(Rgba::BLUE)),
        Ok(Rgba::BLUE)
    );
    assert_eq!(
        parse_color_input(&ColorInput::from("not-a-color")),
        Ok(magenta)
    );

    // Negative control: inherited JS Object prototype keys return ColorParseError.
    for rejected in ["constructor", "__proto__", "CONSTRUCTOR", "__PROTO__"] {
        assert_eq!(
            parse_color_input(&ColorInput::from(rejected)),
            Err(ColorParseError)
        );
    }
}
