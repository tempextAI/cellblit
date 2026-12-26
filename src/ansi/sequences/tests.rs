use super::*;

// =========================================================================
// ANSI Escape Sequence Format Tests
// All CSI sequences start with ESC [ (0x1B 0x5B)
// All OSC sequences start with ESC ] (0x1B 0x5D) and end with BEL (0x07) or ST
// =========================================================================

/// Helper to verify a string starts with CSI (ESC [)
fn starts_with_csi(s: &str) -> bool {
    s.starts_with("\x1b[")
}

/// Helper to verify a string starts with OSC (ESC ])
fn starts_with_osc(s: &str) -> bool {
    s.starts_with("\x1b]")
}

// =========================================================================
// Screen Control Sequences (ECMA-48 Section 8.3)
// =========================================================================

#[test]
fn test_reset_sgr0() {
    // SGR 0 - Reset all attributes (ECMA-48 8.3.117)
    assert_eq!(RESET, "\x1b[0m");
    assert!(starts_with_csi(RESET));
    assert!(RESET.ends_with('m'));
}

#[test]
fn test_clear_screen_ed2() {
    // ED 2 - Erase entire display (ECMA-48 8.3.39)
    assert_eq!(CLEAR_SCREEN, "\x1b[2J");
    assert!(starts_with_csi(CLEAR_SCREEN));
    assert!(CLEAR_SCREEN.ends_with('J'));
}

#[test]
fn test_clear_screen_below_ed0() {
    // ED 0 - Erase from cursor to end of display (ECMA-48 8.3.39)
    assert_eq!(CLEAR_SCREEN_BELOW, "\x1b[J");
    assert!(starts_with_csi(CLEAR_SCREEN_BELOW));
}

#[test]
fn test_clear_screen_above_ed1() {
    // ED 1 - Erase from start of display to cursor (ECMA-48 8.3.39)
    assert_eq!(CLEAR_SCREEN_ABOVE, "\x1b[1J");
    assert!(starts_with_csi(CLEAR_SCREEN_ABOVE));
}

#[test]
fn test_clear_line_el2() {
    // EL 2 - Erase entire line (ECMA-48 8.3.41)
    assert_eq!(CLEAR_LINE, "\x1b[2K");
    assert!(starts_with_csi(CLEAR_LINE));
    assert!(CLEAR_LINE.ends_with('K'));
}

#[test]
fn test_clear_line_right_el0() {
    // EL 0 - Erase from cursor to end of line (ECMA-48 8.3.41)
    assert_eq!(CLEAR_LINE_RIGHT, "\x1b[K");
    assert!(starts_with_csi(CLEAR_LINE_RIGHT));
}

#[test]
fn test_clear_line_left_el1() {
    // EL 1 - Erase from start of line to cursor (ECMA-48 8.3.41)
    assert_eq!(CLEAR_LINE_LEFT, "\x1b[1K");
    assert!(starts_with_csi(CLEAR_LINE_LEFT));
}

// =========================================================================
// Cursor Control Sequences
// =========================================================================

#[test]
fn test_cursor_hide_dectcem() {
    // DECTCEM - DEC Text Cursor Enable Mode (hide)
    // CSI ? 25 l
    assert_eq!(CURSOR_HIDE, "\x1b[?25l");
    assert!(starts_with_csi(CURSOR_HIDE));
    assert!(CURSOR_HIDE.contains("?25"));
    assert!(CURSOR_HIDE.ends_with('l'));
}

#[test]
fn test_cursor_show_dectcem() {
    // DECTCEM - DEC Text Cursor Enable Mode (show)
    // CSI ? 25 h
    assert_eq!(CURSOR_SHOW, "\x1b[?25h");
    assert!(starts_with_csi(CURSOR_SHOW));
    assert!(CURSOR_SHOW.contains("?25"));
    assert!(CURSOR_SHOW.ends_with('h'));
}

#[test]
fn test_cursor_save_decsc() {
    // DECSC - DEC Save Cursor (ESC 7)
    assert_eq!(CURSOR_SAVE, "\x1b7");
    assert!(CURSOR_SAVE.starts_with('\x1b'));
    assert_eq!(CURSOR_SAVE.len(), 2);
}

#[test]
fn test_cursor_restore_decrc() {
    // DECRC - DEC Restore Cursor (ESC 8)
    assert_eq!(CURSOR_RESTORE, "\x1b8");
    assert!(CURSOR_RESTORE.starts_with('\x1b'));
    assert_eq!(CURSOR_RESTORE.len(), 2);
}

#[test]
fn test_cursor_home_cup() {
    // CUP - Cursor Position to (1,1) (ECMA-48 8.3.21)
    // CSI H with no parameters defaults to (1,1)
    assert_eq!(CURSOR_HOME, "\x1b[H");
    assert!(starts_with_csi(CURSOR_HOME));
    assert!(CURSOR_HOME.ends_with('H'));
}

#[test]
fn test_cursor_color_reset_osc112() {
    // OSC 112 - Reset cursor color to default
    assert_eq!(CURSOR_COLOR_RESET, "\x1b]112\x07");
    assert!(starts_with_osc(CURSOR_COLOR_RESET));
    assert!(CURSOR_COLOR_RESET.ends_with('\x07')); // BEL terminator
}

#[test]
fn test_cursor_color_function_osc12() {
    // OSC 12 - Set cursor color to RGB
    let result = cursor_color(255, 128, 0);
    assert!(starts_with_osc(&result));
    assert!(result.contains("12;"));
    assert!(result.contains("#ff8000"));
    assert!(result.ends_with('\x07'));

    // Test black
    let black = cursor_color(0, 0, 0);
    assert!(black.contains("#000000"));

    // Test white
    let white = cursor_color(255, 255, 255);
    assert!(white.contains("#ffffff"));
}

// =========================================================================
// Alternative Screen Buffer (xterm)
// =========================================================================

#[test]
fn test_alt_screen_on_dec1049() {
    // DECSET 1049 - Enable alternative screen buffer
    // CSI ? 1049 h
    assert_eq!(ALT_SCREEN_ON, "\x1b[?1049h");
    assert!(starts_with_csi(ALT_SCREEN_ON));
    assert!(ALT_SCREEN_ON.contains("?1049"));
    assert!(ALT_SCREEN_ON.ends_with('h'));
}

#[test]
fn test_alt_screen_off_dec1049() {
    // DECRST 1049 - Disable alternative screen buffer
    // CSI ? 1049 l
    assert_eq!(ALT_SCREEN_OFF, "\x1b[?1049l");
    assert!(starts_with_csi(ALT_SCREEN_OFF));
    assert!(ALT_SCREEN_OFF.contains("?1049"));
    assert!(ALT_SCREEN_OFF.ends_with('l'));
}

// =========================================================================
// Mouse Tracking (xterm)
// =========================================================================

#[test]
fn test_mouse_on_sgr1006() {
    // Enable mouse tracking:
    // - 1003: Any-event tracking
    // - 1006: SGR extended coordinates
    assert_eq!(MOUSE_ON, "\x1b[?1003h\x1b[?1006h");
    assert!(MOUSE_ON.contains("?1003h")); // Any-event mode
    assert!(MOUSE_ON.contains("?1006h")); // SGR extended
}

#[test]
fn test_mouse_off() {
    // Disable mouse tracking (reverse order)
    assert_eq!(MOUSE_OFF, "\x1b[?1003l\x1b[?1006l");
    assert!(MOUSE_OFF.contains("?1003l"));
    assert!(MOUSE_OFF.contains("?1006l"));
}

#[test]
fn test_mouse_clicks_on_and_off_use_decset_1000_with_sgr_1006() -> Result<(), &'static str> {
    // Click-only tracking enables DECSET 1000 (press/release) + SGR 1006 and
    // leaves motion modes (1002/1003) off so native terminal drag selection works.
    assert_eq!(MOUSE_CLICKS_ON, "\x1b[?1000h\x1b[?1006h");
    assert_eq!(MOUSE_CLICKS_OFF, "\x1b[?1000l\x1b[?1006l");
    assert_ne!(MOUSE_CLICKS_ON, MOUSE_ON);
    assert_ne!(MOUSE_CLICKS_OFF, MOUSE_OFF);

    // Negative controls: no motion modes or mismatched terminators.
    assert!(!MOUSE_CLICKS_ON.contains("?1002h"));
    assert!(!MOUSE_CLICKS_ON.contains("?1003h"));
    assert!(!MOUSE_CLICKS_ON.contains("?1000l"));
    assert!(!MOUSE_CLICKS_OFF.contains("?1002l"));
    assert!(!MOUSE_CLICKS_OFF.contains("?1003l"));
    assert!(!MOUSE_CLICKS_OFF.contains("?1000h"));

    // Verify each DECSET mode enabled by MOUSE_CLICKS_ON is reset by MOUSE_CLICKS_OFF.
    let enabled_modes: Vec<&str> = MOUSE_CLICKS_ON
        .split("\x1b[?")
        .filter(|part| !part.is_empty())
        .map(|part| {
            part.strip_suffix('h')
                .ok_or("MOUSE_CLICKS_ON entry must end with 'h'")
        })
        .collect::<Result<_, _>>()?;
    let disabled_modes: Vec<&str> = MOUSE_CLICKS_OFF
        .split("\x1b[?")
        .filter(|part| !part.is_empty())
        .map(|part| {
            part.strip_suffix('l')
                .ok_or("MOUSE_CLICKS_OFF entry must end with 'l'")
        })
        .collect::<Result<_, _>>()?;

    assert_eq!(enabled_modes, vec!["1000", "1006"]);
    assert_eq!(disabled_modes, enabled_modes);
    Ok(())
}

// =========================================================================
// Bracketed Paste Mode (xterm)
// =========================================================================

#[test]
fn test_bracketed_paste_on() {
    // DECSET 2004 - Enable bracketed paste
    assert_eq!(BRACKETED_PASTE_ON, "\x1b[?2004h");
    assert!(starts_with_csi(BRACKETED_PASTE_ON));
    assert!(BRACKETED_PASTE_ON.contains("?2004"));
}

#[test]
fn test_bracketed_paste_off() {
    // DECRST 2004 - Disable bracketed paste
    assert_eq!(BRACKETED_PASTE_OFF, "\x1b[?2004l");
    assert!(starts_with_csi(BRACKETED_PASTE_OFF));
}

// =========================================================================
// Focus Tracking (xterm)
// =========================================================================

#[test]
fn test_focus_on() {
    // DECSET 1004 - Enable focus reporting
    assert_eq!(FOCUS_ON, "\x1b[?1004h");
    assert!(starts_with_csi(FOCUS_ON));
    assert!(FOCUS_ON.contains("?1004"));
}

#[test]
fn test_focus_off() {
    // DECRST 1004 - Disable focus reporting
    assert_eq!(FOCUS_OFF, "\x1b[?1004l");
    assert!(starts_with_csi(FOCUS_OFF));
}

// =========================================================================
// Color-Scheme Update Notifications (mode 2031)
// =========================================================================

#[test]
fn test_color_scheme_updates_on() {
    // DECSET 2031 - subscribe to CSI ? 997 ; Ps n notifications.
    assert_eq!(COLOR_SCHEME_UPDATES_ON, "\x1b[?2031h");
    assert!(starts_with_csi(COLOR_SCHEME_UPDATES_ON));
    assert!(COLOR_SCHEME_UPDATES_ON.contains("?2031"));
}

#[test]
fn test_color_scheme_updates_off() {
    // DECRST 2031 - unsubscribe, so the shell that owns the terminal next
    // is not sent scheme notices.
    assert_eq!(COLOR_SCHEME_UPDATES_OFF, "\x1b[?2031l");
    assert!(starts_with_csi(COLOR_SCHEME_UPDATES_OFF));
    assert!(COLOR_SCHEME_UPDATES_OFF.ends_with('l'));
}

// =========================================================================
// Terminal Size Query
// =========================================================================

#[test]
fn test_request_size_xtwinops() {
    // XTWINOPS 18 - Report text area size in characters
    assert_eq!(REQUEST_SIZE, "\x1b[18t");
    assert!(starts_with_csi(REQUEST_SIZE));
    assert!(REQUEST_SIZE.ends_with('t'));
}

// =========================================================================
// Query Sequences Module
// =========================================================================

#[test]
fn test_query_device_attributes_da1() {
    // DA1 - Primary Device Attributes
    // CSI c (or CSI 0 c)
    assert_eq!(query::DEVICE_ATTRIBUTES, "\x1b[c");
    assert!(starts_with_csi(query::DEVICE_ATTRIBUTES));
    assert!(query::DEVICE_ATTRIBUTES.ends_with('c'));
}

#[test]
fn test_query_device_attributes_secondary_da2() {
    // DA2 - Secondary Device Attributes
    // CSI > c (or CSI > 0 c)
    assert_eq!(query::DEVICE_ATTRIBUTES_SECONDARY, "\x1b[>c");
    assert!(starts_with_csi(query::DEVICE_ATTRIBUTES_SECONDARY));
    assert!(query::DEVICE_ATTRIBUTES_SECONDARY.contains('>'));
}

#[test]
fn test_query_xtversion() {
    // XTVERSION - Request xterm version string
    // CSI > 0 q
    assert_eq!(query::XTVERSION, "\x1b[>0q");
    assert!(starts_with_csi(query::XTVERSION));
    assert!(query::XTVERSION.ends_with('q'));
}

#[test]
fn test_query_pixel_resolution() {
    // XTWINOPS 14 - Report text area size in pixels
    assert_eq!(query::PIXEL_RESOLUTION, "\x1b[14t");
    assert!(starts_with_csi(query::PIXEL_RESOLUTION));
    assert!(query::PIXEL_RESOLUTION.ends_with('t'));
}

#[test]
fn test_query_kitty_keyboard() {
    // Kitty keyboard protocol query
    // CSI ? u
    assert_eq!(query::KITTY_KEYBOARD, "\x1b[?u");
    assert!(starts_with_csi(query::KITTY_KEYBOARD));
    assert!(query::KITTY_KEYBOARD.ends_with('u'));
}

// =========================================================================
// Title Sequences (OSC)
// =========================================================================

#[test]
fn test_title_prefix_osc0() {
    // OSC 0 - Set window title
    // OSC 0 ; <title> ST
    assert_eq!(TITLE_PREFIX, "\x1b]0;");
    assert!(starts_with_osc(TITLE_PREFIX));
    assert!(TITLE_PREFIX.contains("0;"));
}

#[test]
fn test_title_suffix_st() {
    // ST - String Terminator (ESC \)
    assert_eq!(TITLE_SUFFIX, "\x1b\\");
    assert!(TITLE_SUFFIX.starts_with('\x1b'));
    assert_eq!(TITLE_SUFFIX.len(), 2);
}

#[test]
fn test_title_sequence_complete() {
    let mut term = crate::terminal::Terminal::new(Vec::new());
    assert!(term.set_title("Test Title").is_ok());
    let output = String::from_utf8_lossy(term.writer_mut()).into_owned();
    assert_eq!(output, format!("{TITLE_PREFIX}Test Title{TITLE_SUFFIX}"));
}

// =========================================================================
// Soft Reset
// =========================================================================

#[test]
fn test_soft_reset_ris() {
    // RIS - Reset to Initial State (ESC c)
    assert_eq!(SOFT_RESET, "\x1bc");
    assert!(SOFT_RESET.starts_with('\x1b'));
    assert_eq!(SOFT_RESET.len(), 2);
}

// =========================================================================
// Cursor Style Module (DECSCUSR)
// =========================================================================

#[test]
fn test_cursor_style_block_blink() {
    // DECSCUSR 1 - Blinking block cursor
    assert_eq!(cursor_style::BLOCK_BLINK, "\x1b[1 q");
    assert!(starts_with_csi(cursor_style::BLOCK_BLINK));
    assert!(cursor_style::BLOCK_BLINK.ends_with(" q"));
}

#[test]
fn test_cursor_style_block_steady() {
    // DECSCUSR 2 - Steady block cursor
    assert_eq!(cursor_style::BLOCK_STEADY, "\x1b[2 q");
    assert!(cursor_style::BLOCK_STEADY.contains('2'));
}

#[test]
fn test_cursor_style_underline_blink() {
    // DECSCUSR 3 - Blinking underline cursor
    assert_eq!(cursor_style::UNDERLINE_BLINK, "\x1b[3 q");
    assert!(cursor_style::UNDERLINE_BLINK.contains('3'));
}

#[test]
fn test_cursor_style_underline_steady() {
    // DECSCUSR 4 - Steady underline cursor
    assert_eq!(cursor_style::UNDERLINE_STEADY, "\x1b[4 q");
    assert!(cursor_style::UNDERLINE_STEADY.contains('4'));
}

#[test]
fn test_cursor_style_bar_blink() {
    // DECSCUSR 5 - Blinking bar cursor
    assert_eq!(cursor_style::BAR_BLINK, "\x1b[5 q");
    assert!(cursor_style::BAR_BLINK.contains('5'));
}

#[test]
fn test_cursor_style_bar_steady() {
    // DECSCUSR 6 - Steady bar cursor
    assert_eq!(cursor_style::BAR_STEADY, "\x1b[6 q");
    assert!(cursor_style::BAR_STEADY.contains('6'));
}

// =========================================================================
// Synchronized Output Module
// =========================================================================

#[test]
fn test_sync_begin() {
    // DECSET 2026 - Begin synchronized update
    assert_eq!(sync::BEGIN, "\x1b[?2026h");
    assert!(starts_with_csi(sync::BEGIN));
    assert!(sync::BEGIN.contains("?2026"));
    assert!(sync::BEGIN.ends_with('h'));
}

#[test]
fn test_sync_end() {
    // DECRST 2026 - End synchronized update
    assert_eq!(sync::END, "\x1b[?2026l");
    assert!(starts_with_csi(sync::END));
    assert!(sync::END.contains("?2026"));
    assert!(sync::END.ends_with('l'));
}

// =========================================================================
// Color Reset Module
// =========================================================================

#[test]
fn test_color_fg_default_sgr39() {
    // SGR 39 - Default foreground color
    assert_eq!(color::FG_DEFAULT, "\x1b[39m");
    assert!(starts_with_csi(color::FG_DEFAULT));
    assert!(color::FG_DEFAULT.ends_with('m'));
}

#[test]
fn test_color_bg_default_sgr49() {
    // SGR 49 - Default background color
    assert_eq!(color::BG_DEFAULT, "\x1b[49m");
    assert!(starts_with_csi(color::BG_DEFAULT));
    assert!(color::BG_DEFAULT.ends_with('m'));
}

// =========================================================================
// Attribute Reset Module
// =========================================================================

#[test]
fn test_attr_reset_intensity_sgr22() {
    // SGR 22 - Normal intensity (neither bold nor dim)
    assert_eq!(attr::RESET_INTENSITY, "\x1b[22m");
    assert!(starts_with_csi(attr::RESET_INTENSITY));
}

#[test]
fn test_attr_reset_italic_sgr23() {
    // SGR 23 - Not italic
    assert_eq!(attr::RESET_ITALIC, "\x1b[23m");
    assert!(starts_with_csi(attr::RESET_ITALIC));
}

#[test]
fn test_attr_reset_underline_sgr24() {
    // SGR 24 - Not underlined
    assert_eq!(attr::RESET_UNDERLINE, "\x1b[24m");
    assert!(starts_with_csi(attr::RESET_UNDERLINE));
}

#[test]
fn test_attr_reset_blink_sgr25() {
    // SGR 25 - Not blinking
    assert_eq!(attr::RESET_BLINK, "\x1b[25m");
    assert!(starts_with_csi(attr::RESET_BLINK));
}

#[test]
fn test_attr_reset_inverse_sgr27() {
    // SGR 27 - Not reversed
    assert_eq!(attr::RESET_INVERSE, "\x1b[27m");
    assert!(starts_with_csi(attr::RESET_INVERSE));
}

#[test]
fn test_attr_reset_hidden_sgr28() {
    // SGR 28 - Not hidden
    assert_eq!(attr::RESET_HIDDEN, "\x1b[28m");
    assert!(starts_with_csi(attr::RESET_HIDDEN));
}

#[test]
fn test_attr_reset_strikethrough_sgr29() {
    // SGR 29 - Not crossed out
    assert_eq!(attr::RESET_STRIKETHROUGH, "\x1b[29m");
    assert!(starts_with_csi(attr::RESET_STRIKETHROUGH));
}

// =========================================================================
// Sequence Structure Validation
// =========================================================================

#[test]
fn test_all_csi_sequences_have_terminator() -> Result<(), &'static str> {
    // CSI sequences must start with ESC [ and end with their ECMA-48 final byte
    let csi_sequences = [
        (RESET, 'm'),
        (CLEAR_SCREEN, 'J'),
        (CLEAR_SCREEN_BELOW, 'J'),
        (CLEAR_SCREEN_ABOVE, 'J'),
        (CLEAR_LINE, 'K'),
        (CLEAR_LINE_RIGHT, 'K'),
        (CLEAR_LINE_LEFT, 'K'),
        (CURSOR_HIDE, 'l'),
        (CURSOR_SHOW, 'h'),
        (CURSOR_HOME, 'H'),
        (ALT_SCREEN_ON, 'h'),
        (ALT_SCREEN_OFF, 'l'),
        (BRACKETED_PASTE_ON, 'h'),
        (BRACKETED_PASTE_OFF, 'l'),
        (FOCUS_ON, 'h'),
        (FOCUS_OFF, 'l'),
        (COLOR_SCHEME_UPDATES_ON, 'h'),
        (COLOR_SCHEME_UPDATES_OFF, 'l'),
        (REQUEST_SIZE, 't'),
    ];

    let mut terminators = Vec::with_capacity(csi_sequences.len());
    for (seq, expected_terminator) in csi_sequences {
        assert!(
            starts_with_csi(seq),
            "Sequence {seq:?} should start with CSI"
        );
        let last_char = seq.chars().last().ok_or("CSI sequence must not be empty")?;
        assert!(
            last_char.is_ascii_alphabetic(),
            "Sequence {seq:?} should end with letter, got {last_char:?}"
        );
        assert_eq!(
            last_char, expected_terminator,
            "Sequence {seq:?} should end with {expected_terminator:?}"
        );
        terminators.push(last_char);
    }

    assert_eq!(
        terminators.as_slice(),
        &[
            'm', 'J', 'J', 'J', 'K', 'K', 'K', 'l', 'h', 'H', 'h', 'l', 'h', 'l', 'h', 'l', 'h',
            'l', 't'
        ]
    );
    Ok(())
}

#[test]
fn test_all_sequences_are_valid_utf8() {
    // All sequences should be valid UTF-8 strings
    let all_sequences: &[&str] = &[
        RESET,
        CLEAR_SCREEN,
        CLEAR_SCREEN_BELOW,
        CLEAR_SCREEN_ABOVE,
        CLEAR_LINE,
        CLEAR_LINE_RIGHT,
        CLEAR_LINE_LEFT,
        CURSOR_HIDE,
        CURSOR_SHOW,
        CURSOR_SAVE,
        CURSOR_RESTORE,
        CURSOR_HOME,
        CURSOR_COLOR_RESET,
        ALT_SCREEN_ON,
        ALT_SCREEN_OFF,
        MOUSE_ON,
        MOUSE_OFF,
        MOUSE_CLICKS_ON,
        MOUSE_CLICKS_OFF,
        BRACKETED_PASTE_ON,
        BRACKETED_PASTE_OFF,
        FOCUS_ON,
        FOCUS_OFF,
        COLOR_SCHEME_UPDATES_ON,
        COLOR_SCHEME_UPDATES_OFF,
        REQUEST_SIZE,
        TITLE_PREFIX,
        TITLE_SUFFIX,
        SOFT_RESET,
        query::DEVICE_ATTRIBUTES,
        query::DEVICE_ATTRIBUTES_SECONDARY,
        query::XTVERSION,
        query::PIXEL_RESOLUTION,
        query::KITTY_KEYBOARD,
        cursor_style::BLOCK_BLINK,
        cursor_style::BLOCK_STEADY,
        cursor_style::UNDERLINE_BLINK,
        cursor_style::UNDERLINE_STEADY,
        cursor_style::BAR_BLINK,
        cursor_style::BAR_STEADY,
        cursor_style::DEFAULT,
        sync::BEGIN,
        sync::END,
        color::FG_DEFAULT,
        color::BG_DEFAULT,
        attr::RESET_INTENSITY,
        attr::RESET_ITALIC,
        attr::RESET_UNDERLINE,
        attr::RESET_BLINK,
        attr::RESET_INVERSE,
        attr::RESET_HIDDEN,
        attr::RESET_STRIKETHROUGH,
    ];

    for seq in all_sequences {
        // If we got here, the string is valid UTF-8 (Rust guarantees this)
        assert!(!seq.is_empty(), "Sequence should not be empty");
        // Verify ESC character is present
        assert!(
            seq.contains('\x1b'),
            "Sequence {seq:?} should contain ESC character"
        );
    }
}

#[test]
fn test_set_reset_pairs() -> Result<(), &'static str> {
    // Verify that DECSET/DECRST pairs share the same mode prefix and use opposite h/l terminators
    let pairs = [
        (CURSOR_HIDE, CURSOR_SHOW),
        (ALT_SCREEN_ON, ALT_SCREEN_OFF),
        (BRACKETED_PASTE_ON, BRACKETED_PASTE_OFF),
        (FOCUS_ON, FOCUS_OFF),
        (COLOR_SCHEME_UPDATES_ON, COLOR_SCHEME_UPDATES_OFF),
        (sync::BEGIN, sync::END),
    ];

    let mut pair_shapes = Vec::with_capacity(pairs.len());
    for (first_seq, second_seq) in pairs {
        let first_last = first_seq
            .chars()
            .last()
            .ok_or("first sequence in pair must not be empty")?;
        let second_last = second_seq
            .chars()
            .last()
            .ok_or("second sequence in pair must not be empty")?;

        let first_prefix = first_seq
            .strip_suffix(first_last)
            .ok_or("first sequence must end with its last char")?;
        let second_prefix = second_seq
            .strip_suffix(second_last)
            .ok_or("second sequence must end with its last char")?;

        assert_eq!(
            first_prefix, second_prefix,
            "SET and RESET pair must target the same DEC private mode"
        );
        assert!(
            first_last == 'h' || first_last == 'l',
            "SET sequence should end with h or l"
        );
        assert!(
            second_last == 'h' || second_last == 'l',
            "RESET sequence should end with h or l"
        );
        assert_ne!(
            first_last, second_last,
            "SET and RESET should have opposite terminators"
        );
        pair_shapes.push((first_prefix, first_last, second_last));
    }

    assert_eq!(
        pair_shapes.as_slice(),
        &[
            ("\x1b[?25", 'l', 'h'),
            ("\x1b[?1049", 'h', 'l'),
            ("\x1b[?2004", 'h', 'l'),
            ("\x1b[?1004", 'h', 'l'),
            ("\x1b[?2031", 'h', 'l'),
            ("\x1b[?2026", 'h', 'l'),
        ]
    );
    Ok(())
}
