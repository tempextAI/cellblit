use super::*;

fn hints(term: &str, term_program: &str) -> EnvHints {
    EnvHints {
        term: term.to_string(),
        term_program: term_program.to_string(),
        ..EnvHints::default()
    }
}

#[test]
fn test_parse_pixel_resolution() {
    let response = "\x1b[4;900;1440t";
    assert_eq!(parse_pixel_resolution(response), Some((1440, 900)));
}

#[test]
fn test_apply_query_response_flags() {
    let mut caps = Capabilities {
        kitty_keyboard: false,
        explicit_width: false,
        sgr_pixels: false,
        ..Capabilities::default()
    };

    caps.apply_query_response("\x1b[?u");
    caps.apply_query_response("\x1b[4;900;1440t");

    assert!(caps.kitty_keyboard);
    assert!(!caps.explicit_width);
    assert!(caps.sgr_pixels);

    caps.apply_query_response("WezTerm 20240203");
    assert!(caps.hyperlinks);
    assert!(caps.sync_output);
}

#[test]
fn test_color_support_ordering() {
    assert!(ColorSupport::TrueColor > ColorSupport::Extended);
    assert!(ColorSupport::Extended > ColorSupport::Basic);
    assert!(ColorSupport::Basic > ColorSupport::None);
}

#[test]
fn test_capabilities_default() {
    // Default should be conservative for unknown/basic terminals
    let caps = Capabilities::default();
    assert_eq!(
        caps.color,
        ColorSupport::Basic,
        "Default should assume basic color, not TrueColor"
    );
    assert!(!caps.unicode, "Default should not assume Unicode support");
    assert!(!caps.hyperlinks, "Default should disable hyperlinks");
    assert!(!caps.sync_output, "Default should disable sync output");
    assert!(!caps.mouse, "Default should disable mouse");
    assert!(!caps.focus, "Default should disable focus events");
    assert!(
        !caps.bracketed_paste,
        "Default should disable bracketed paste"
    );
    assert!(
        !caps.explicit_cursor_positioning,
        "Default should disable explicit cursor positioning"
    );
    assert!(
        !caps.color_scheme_updates,
        "Default should disable color-scheme updates"
    );
    assert!(
        !caps.supports_line_edit,
        "Default should keep ICH/DCH/ECH/EL off, so an unknown profile gets the cell rewrite"
    );
}

#[test]
fn test_color_scheme_defaults_to_unknown() {
    // Guessing light or dark would make a consumer pick a palette on no
    // evidence; a terminal that never answers must stay Unknown.
    assert_eq!(ColorScheme::default(), ColorScheme::Unknown);
}

#[test]
fn test_is_xterm_compatible() {
    // Compatible terminals
    assert!(Capabilities::is_xterm_compatible("xterm"));
    assert!(Capabilities::is_xterm_compatible("xterm-256color"));
    assert!(Capabilities::is_xterm_compatible("screen"));
    assert!(Capabilities::is_xterm_compatible("screen-256color"));
    assert!(Capabilities::is_xterm_compatible("tmux-256color"));
    assert!(Capabilities::is_xterm_compatible("rxvt-unicode"));
    assert!(Capabilities::is_xterm_compatible("linux"));
    assert!(Capabilities::is_xterm_compatible("alacritty"));
    assert!(Capabilities::is_xterm_compatible("kitty"));
    assert!(Capabilities::is_xterm_compatible("wezterm"));
    assert!(Capabilities::is_xterm_compatible("ghostty"));

    // Not compatible (empty or unknown)
    assert!(!Capabilities::is_xterm_compatible(""));
    assert!(!Capabilities::is_xterm_compatible("dumb"));
    assert!(!Capabilities::is_xterm_compatible("unknown"));
}

// === Hyperlink detection tests ===

#[test]
fn test_hyperlinks_via_term_program() {
    assert!(Capabilities::detect_hyperlinks(&hints(
        "xterm-256color",
        "WezTerm"
    )));
    assert!(Capabilities::detect_hyperlinks(&hints(
        "alacritty",
        "Alacritty"
    )));
    assert!(Capabilities::detect_hyperlinks(&hints(
        "xterm-256color",
        "kitty"
    )));
    assert!(Capabilities::detect_hyperlinks(&hints(
        "xterm-256color",
        "ghostty"
    )));
    assert!(Capabilities::detect_hyperlinks(&hints(
        "xterm-256color",
        "iTerm.app"
    )));
    assert!(Capabilities::detect_hyperlinks(&hints(
        "xterm-256color",
        "Hyper"
    )));
}

#[test]
fn test_hyperlinks_via_term() {
    assert!(Capabilities::detect_hyperlinks(&hints("xterm-kitty", "")));
    assert!(Capabilities::detect_hyperlinks(&hints("kitty", "")));
    assert!(Capabilities::detect_hyperlinks(&hints("ghostty", "")));
    assert!(Capabilities::detect_hyperlinks(&hints("wezterm", "")));
    assert!(Capabilities::detect_hyperlinks(&hints("alacritty", "")));
}

#[test]
fn genterm_xtversion_reply_promotes_kitty_graphics() {
    // GenTerm answers XTVERSION as `DCS > | GenTerm <version> ST`; the
    // name never says kitty, yet the pane draws kitty graphics.
    let mut caps = Capabilities::default();
    caps.apply_query_response("\x1bP>|GenTerm 0.2.5-rc.8\x1b\\");
    assert!(caps.kitty_graphics);
    let mut plain = Capabilities::default();
    plain.apply_query_response("\x1bP>|XTerm(388)\x1b\\");
    assert!(!plain.kitty_graphics);
}

#[test]
fn sync_output_detected_from_a_genterm_pane() {
    // TERM_PROGRAM names the pane; TERM is inherited and says nothing.
    let plain = hints("xterm-256color", "");
    let by_program = hints("xterm-256color", "GenTerm");
    let mut env_only = hints("xterm-256color", "");
    env_only.genterm_env = true;

    assert!(Capabilities::detect_sync(&by_program));
    assert!(Capabilities::detect_sync(&env_only));
    assert!(!Capabilities::detect_sync(&plain));
    assert_ne!(
        Capabilities::detect_sync(&by_program),
        Capabilities::detect_sync(&plain)
    );
    assert_ne!(
        Capabilities::detect_sync(&env_only),
        Capabilities::detect_sync(&plain)
    );
}

#[test]
fn hyperlinks_and_notifications_detected_from_a_managed_genterm_pane() {
    // GENTERM_ENV=1 alone is the contract; TERM_PROGRAM is inherited
    // through hops and can even read ghostty in a core-only embedding.
    let mut env_only = hints("xterm-256color", "");
    env_only.genterm_env = true;
    assert!(Capabilities::detect_hyperlinks(&env_only));
    assert!(Capabilities::detect_notifications(&env_only));
    // TERM_PROGRAM=GenTerm without the env marker proves nothing.
    assert!(!Capabilities::detect_hyperlinks(&hints(
        "xterm-256color",
        "GenTerm"
    )));
    assert!(!Capabilities::detect_notifications(&hints(
        "xterm-256color",
        "GenTerm"
    )));
}

#[test]
fn hyperlinks_and_notifications_off_inside_a_multiplexer_even_under_genterm() {
    let mut outside = hints("xterm-256color", "");
    outside.genterm_env = true;
    let mut inside_tmux = outside.clone();
    inside_tmux.tmux = true;
    let mut inside_zellij = outside.clone();
    inside_zellij.zellij = true;

    assert!(Capabilities::detect_hyperlinks(&outside));
    assert!(Capabilities::detect_notifications(&outside));
    assert!(!Capabilities::detect_hyperlinks(&inside_tmux));
    assert!(!Capabilities::detect_notifications(&inside_tmux));
    assert!(!Capabilities::detect_hyperlinks(&inside_zellij));
    assert!(!Capabilities::detect_notifications(&inside_zellij));
    assert_ne!(
        Capabilities::detect_hyperlinks(&outside),
        Capabilities::detect_hyperlinks(&inside_tmux)
    );
    assert_ne!(
        Capabilities::detect_notifications(&outside),
        Capabilities::detect_notifications(&inside_zellij)
    );
}

#[test]
fn sync_output_still_off_inside_a_multiplexer_even_under_genterm() {
    // Inside tmux the multiplexer owns the screen; the pane host does
    // not change that.
    let mut h = hints("xterm-256color", "GenTerm");
    h.genterm_env = true;
    h.tmux = true;
    assert!(!Capabilities::detect_sync(&h));
}

#[test]
fn kitty_graphics_detected_from_a_genterm_pane_without_kitty_variables() {
    // A real GenTerm pane: TERM_PROGRAM names it, GENTERM_ENV marks it,
    // and neither TERM nor KITTY_WINDOW_ID mentions kitty.
    let plain = hints("xterm-256color", "");
    let by_program = hints("xterm-256color", "GenTerm");
    let mut env_only = hints("xterm-256color", "");
    env_only.genterm_env = true;

    assert!(Capabilities::detect_kitty_graphics(&by_program));
    assert!(Capabilities::detect_kitty_graphics(&env_only));
    assert!(!Capabilities::detect_kitty_graphics(&plain));
    assert_ne!(
        Capabilities::detect_kitty_graphics(&by_program),
        Capabilities::detect_kitty_graphics(&plain)
    );
    assert_ne!(
        Capabilities::detect_kitty_graphics(&env_only),
        Capabilities::detect_kitty_graphics(&plain)
    );
}

#[test]
fn kitty_graphics_detected_from_kitty_and_ghostty_names_or_window_id() {
    assert!(Capabilities::detect_kitty_graphics(&hints(
        "xterm-kitty",
        ""
    )));
    assert!(Capabilities::detect_kitty_graphics(&hints(
        "xterm-256color",
        "ghostty"
    )));
    let mut by_id = hints("linux", "");
    by_id.kitty_window_id = true;
    assert!(Capabilities::detect_kitty_graphics(&by_id));
}

#[test]
fn kitty_graphics_stays_off_for_terminals_that_never_draw_it() {
    assert!(!Capabilities::detect_kitty_graphics(&hints(
        "xterm-256color",
        "Apple_Terminal"
    )));
    assert!(!Capabilities::detect_kitty_graphics(&hints(
        "screen-256color",
        ""
    )));
    assert!(!Capabilities::detect_kitty_graphics(&hints(
        "xterm-256color",
        "WezTerm"
    )));
}

#[test]
fn test_hyperlinks_via_kitty_window_id() {
    let mut hints = hints("linux", "");
    hints.kitty_window_id = true;
    assert!(Capabilities::detect_hyperlinks(&hints));
}

#[test]
fn test_hyperlinks_false_for_unknown() {
    assert!(!Capabilities::detect_hyperlinks(&hints(
        "xterm-256color",
        ""
    )));
    assert!(!Capabilities::detect_hyperlinks(&hints(
        "screen-256color",
        ""
    )));
    assert!(!Capabilities::detect_hyperlinks(&hints("linux", "")));
    assert!(!Capabilities::detect_hyperlinks(&hints("vt100", "")));
    assert!(!Capabilities::detect_hyperlinks(&hints("", "")));
}

// === Sync output detection tests ===

#[test]
fn test_sync_via_term_program() {
    assert!(Capabilities::detect_sync(&hints("xterm-256color", "kitty")));
    assert!(Capabilities::detect_sync(&hints(
        "xterm-256color",
        "Alacritty"
    )));
    assert!(Capabilities::detect_sync(&hints(
        "xterm-256color",
        "WezTerm"
    )));
    assert!(Capabilities::detect_sync(&hints(
        "xterm-256color",
        "ghostty"
    )));
}

#[test]
fn test_sync_via_term() {
    assert!(Capabilities::detect_sync(&hints("xterm-kitty", "")));
    assert!(Capabilities::detect_sync(&hints("kitty", "")));
    assert!(Capabilities::detect_sync(&hints("ghostty", "")));
    assert!(Capabilities::detect_sync(&hints("wezterm", "")));
    assert!(Capabilities::detect_sync(&hints("alacritty", "")));
}

#[test]
fn test_sync_via_kitty_window_id() {
    let mut hints = hints("linux", "");
    hints.kitty_window_id = true;
    assert!(Capabilities::detect_sync(&hints));
}

#[test]
fn test_sync_false_for_unknown() {
    assert!(!Capabilities::detect_sync(&hints("xterm-256color", "")));
    assert!(!Capabilities::detect_sync(&hints("screen-256color", "")));
    assert!(!Capabilities::detect_sync(&hints("tmux-256color", "")));
    assert!(!Capabilities::detect_sync(&hints("linux", "")));
    assert!(!Capabilities::detect_sync(&hints(
        "xterm-256color",
        "iTerm.app"
    )));
}

#[test]
fn test_case_insensitive_term_matching() {
    assert!(Capabilities::detect_hyperlinks(&hints("KITTY", "")));
    assert!(Capabilities::detect_hyperlinks(&hints("Kitty", "")));
    assert!(Capabilities::detect_sync(&hints("ALACRITTY", "")));
    assert!(Capabilities::detect_sync(&hints("Alacritty", "")));
}

#[test]
fn test_tmux_remote_detection_stays_conservative() {
    let mut remote_tmux = hints("tmux-256color", "");
    remote_tmux.tmux = true;
    remote_tmux.ssh = true;

    assert!(!Capabilities::detect_hyperlinks(&remote_tmux));
    assert!(!Capabilities::detect_sync(&remote_tmux));
    assert!(!Capabilities::detect_notifications(&remote_tmux));
    assert_eq!(
        Capabilities::detect_color(&remote_tmux),
        ColorSupport::Extended
    );
    assert_eq!(
        Capabilities::detect_width_method(&remote_tmux),
        WidthMethod::NoZwj
    );
}

#[test]
fn test_zellij_stays_conservative() {
    // Upstream parity (anomalyco/opentui ff7d82e2): zellij is a multiplexer
    // and must be treated as conservatively as tmux — even when the host
    // terminal (here a kitty-class TERM) would otherwise advertise the
    // features, since zellij may not forward every escape sequence.
    let direct = hints("xterm-kitty", "");
    let mut zellij = direct.clone();
    zellij.zellij = true;
    // Force the kitty short-circuit off so we exercise the multiplexer gate.
    zellij.kitty_window_id = false;

    assert!(!Capabilities::detect_hyperlinks(&zellij));
    assert!(!Capabilities::detect_sync(&zellij));
    assert!(!Capabilities::detect_notifications(&zellij));
    assert_eq!(
        Capabilities::detect_width_method(&zellij),
        WidthMethod::NoZwj
    );
    assert_ne!(
        Capabilities::detect_hyperlinks(&zellij),
        Capabilities::detect_hyperlinks(&direct)
    );
    assert_ne!(
        Capabilities::detect_sync(&zellij),
        Capabilities::detect_sync(&direct)
    );
}

#[test]
fn test_windows_terminal_hyperlinks_without_sync() {
    let mut windows_terminal = hints("xterm-256color", "Windows_Terminal");
    windows_terminal.wt_session = true;

    assert!(Capabilities::detect_hyperlinks(&windows_terminal));
    assert!(!Capabilities::detect_sync(&windows_terminal));
    assert_eq!(
        Capabilities::detect_color(&windows_terminal),
        ColorSupport::TrueColor
    );
}

#[test]
fn test_wsl_without_windows_terminal_stays_conservative() {
    let mut wsl = hints("xterm-256color", "");
    wsl.wsl = true;
    let mut wsl_wt = wsl.clone();
    wsl_wt.wt_session = true;

    assert!(!Capabilities::detect_hyperlinks(&wsl));
    assert!(!Capabilities::detect_sync(&wsl));
    assert!(!Capabilities::detect_notifications(&wsl));
    assert_eq!(Capabilities::detect_color(&wsl), ColorSupport::Extended);
    assert_ne!(
        Capabilities::detect_hyperlinks(&wsl),
        Capabilities::detect_hyperlinks(&wsl_wt)
    );
    assert_eq!(Capabilities::detect_color(&wsl_wt), ColorSupport::TrueColor);
}

#[test]
fn test_apple_terminal_is_never_truecolor() {
    // Terminal.app renders no 24-bit color at any version. Sending it
    // truecolor SGR produces the wrong color, not a graceful downgrade, so
    // an inherited COLORTERM must not be allowed to promote it.
    let mut inherited_colorterm = hints("xterm-256color", "Apple_Terminal");
    inherited_colorterm.colorterm = "truecolor".to_string();
    assert_eq!(
        Capabilities::detect_color(&inherited_colorterm),
        ColorSupport::Extended,
        "a COLORTERM inherited from a shell profile must not promote Terminal.app"
    );

    assert_eq!(
        Capabilities::detect_color(&hints("xterm", "Apple_Terminal")),
        ColorSupport::Basic,
        "without a 256-color TERM, Terminal.app is a 16-color terminal"
    );

    // Matching the program name must not depend on the case the terminal
    // happens to export.
    assert_eq!(
        Capabilities::detect_color(&hints("xterm-256color", "apple_terminal")),
        ColorSupport::Extended
    );
}

#[test]
fn test_deny_list_does_not_demote_other_terminals() {
    // The deny-list runs before the COLORTERM check, so it has to be
    // proven that it only catches Terminal.app.
    let mut iterm = hints("xterm-256color", "iTerm.app");
    iterm.colorterm = "truecolor".to_string();
    assert_eq!(
        Capabilities::detect_color(&iterm),
        ColorSupport::TrueColor,
        "iTerm2 does support truecolor and must keep it"
    );
}

#[test]
fn test_notifications_detected_per_terminal() {
    // Every terminal named here is known to handle OSC 9, OSC 777, or both.
    assert!(Capabilities::detect_notifications(&hints(
        "xterm-256color",
        "iTerm.app"
    )));
    assert!(Capabilities::detect_notifications(&hints(
        "xterm-256color",
        "WezTerm"
    )));
    assert!(Capabilities::detect_notifications(&hints(
        "xterm-256color",
        "ghostty"
    )));
    assert!(Capabilities::detect_notifications(&hints(
        "xterm-kitty",
        ""
    )));
    assert!(Capabilities::detect_notifications(&hints(
        "rxvt-unicode-256color",
        ""
    )));

    let mut kitty_window = hints("linux", "");
    kitty_window.kitty_window_id = true;
    assert!(Capabilities::detect_notifications(&kitty_window));
}

#[test]
fn test_notifications_false_without_evidence() {
    // An unhandled OSC is printed as text by the terminal, so guessing
    // costs the user a screenful of garbage; no evidence means no.
    assert!(!Capabilities::detect_notifications(&hints(
        "xterm-256color",
        ""
    )));
    assert!(!Capabilities::detect_notifications(&hints("linux", "")));
    assert!(!Capabilities::detect_notifications(&hints("", "")));
    assert!(
        !Capabilities::default().notifications,
        "the conservative default must not claim notification support"
    );
}

#[test]
fn test_notifications_false_under_a_multiplexer() {
    // tmux and zellij drop OSC sequences they do not recognize, so the
    // notification would be swallowed rather than shown.
    let mut tmux = hints("xterm-kitty", "WezTerm");
    tmux.tmux = true;
    assert!(!Capabilities::detect_notifications(&tmux));

    let mut zellij = hints("xterm-kitty", "WezTerm");
    zellij.zellij = true;
    assert!(!Capabilities::detect_notifications(&zellij));
}

#[test]
fn test_graphics_geometry_defaults_to_unknown() {
    // A missing XTSMGRAPHICS answer means "not asked or not answered", and
    // must never be read as "no limit".
    let caps = Capabilities::default();
    assert_eq!(caps.sixel_max_geometry, None);
    assert_eq!(caps.sixel_color_registers, None);
}

#[test]
fn test_256color_term_is_not_assumed_truecolor() {
    let xterm_256 = hints("xterm-256color", "");
    assert_eq!(
        Capabilities::detect_color(&xterm_256),
        ColorSupport::Extended
    );
}

#[test]
fn conemu_does_not_enable_osc9_notifications() {
    assert!(!Capabilities::detect_notifications(&hints(
        "xterm-256color",
        "ConEmu"
    )));
    assert!(!Capabilities::detect_notifications(&hints(
        "conemu", "ConEmu"
    )));
    let mut conemu = Capabilities::default();
    conemu.apply_xtversion_name("ConEmu 230724");
    assert!(
        !conemu.notifications,
        "ConEmu reads OSC 9 as subcommands and must not enable notifications"
    );
    // Negative control: iTerm2 enables notifications via XTVERSION / TERM_PROGRAM.
    assert!(Capabilities::detect_notifications(&hints(
        "xterm-256color",
        "iTerm.app"
    )));
}

#[test]
fn rex_hyperlinks_detected_from_xtversion_and_term_signals() {
    // GH #42: TERM=rex and TERM=xterm-rex enable OSC 8 hyperlinks even when
    // TERM_PROGRAM is stripped (for example over SSH).
    let mut rex_term = hints("rex", "");
    rex_term.ssh = true;
    assert!(
        Capabilities::detect_hyperlinks(&rex_term),
        "TERM=rex must enable hyperlinks even over SSH"
    );
    let mut xterm_rex = hints("xterm-rex", "");
    xterm_rex.ssh = true;
    assert!(
        Capabilities::detect_hyperlinks(&xterm_rex),
        "TERM=xterm-rex must enable hyperlinks even over SSH"
    );
    assert!(
        Capabilities::is_xterm_compatible("rex"),
        "TERM=rex must be treated as xterm-compatible"
    );

    // XTVERSION naming Rex turns hyperlinks on.
    let mut rex_caps = Capabilities::default();
    rex_caps.apply_query_response("\x1bP>|Rex 0.2.0\x1b\\");
    assert!(
        rex_caps.hyperlinks,
        "Rex XTVERSION reply must enable hyperlinks"
    );

    // Negative control: unrelated XTVERSION replies keep hyperlinks off.
    let mut other = Capabilities::default();
    other.apply_query_response("\x1bP>|XTerm(388)\x1b\\");
    assert!(!other.hyperlinks);
    let mut substring_trap = Capabilities::default();
    substring_trap.apply_query_response("\x1bP>|firefox-term 1.0\x1b\\");
    assert!(
        !substring_trap.hyperlinks,
        "unrelated XTVERSION containing 'rex' substring must not enable hyperlinks"
    );
}

#[test]
fn gnu_screen_stays_256_color_and_wt_session_hyperlink_rules() {
    // GH #69: GNU screen ignores COLORTERM and WT_SESSION and stays at 256 colors.
    let mut screen_plain = hints("screen", "");
    screen_plain.screen = true;
    assert_ne!(
        Capabilities::detect_color(&screen_plain),
        ColorSupport::TrueColor
    );

    let mut screen_colorterm = hints("screen-256color", "");
    screen_colorterm.screen = true;
    screen_colorterm.colorterm = "truecolor".to_string();
    assert_eq!(
        Capabilities::detect_color(&screen_colorterm),
        ColorSupport::Extended,
        "COLORTERM=truecolor under GNU screen must stay 256-color"
    );

    let mut screen_wt = hints("xterm-256color", "");
    screen_wt.screen = true;
    screen_wt.wt_session = true;
    assert_eq!(
        Capabilities::detect_color(&screen_wt),
        ColorSupport::Extended,
        "WT_SESSION under GNU screen must stay 256-color"
    );

    let mut screen_forced = hints("screen-256color", "");
    screen_forced.screen = true;
    screen_forced.force_truecolor = true;
    assert_eq!(
        Capabilities::detect_color(&screen_forced),
        ColorSupport::TrueColor,
        "OPENTUI_FORCE_TRUECOLOR must override GNU screen cap"
    );

    // WT_SESSION hyperlinks (#1976): enabled for empty or xterm* TERM outside
    // multiplexers and SSH, but disabled under SSH, screen, or non-xterm TERM.
    let mut wt_empty = hints("", "");
    wt_empty.wt_session = true;
    assert!(Capabilities::detect_hyperlinks(&wt_empty));

    let mut wt_xterm = hints("xterm-256color", "");
    wt_xterm.wt_session = true;
    assert!(Capabilities::detect_hyperlinks(&wt_xterm));

    let mut wt_ssh = hints("xterm-256color", "");
    wt_ssh.wt_session = true;
    wt_ssh.ssh = true;
    assert!(
        !Capabilities::detect_hyperlinks(&wt_ssh),
        "auto-detected SSH must ignore forwarded WT_SESSION for hyperlinks"
    );

    let mut wt_screen = hints("xterm-256color", "");
    wt_screen.wt_session = true;
    wt_screen.screen = true;
    assert!(!Capabilities::detect_hyperlinks(&wt_screen));

    let mut wt_dumb = hints("dumb", "");
    wt_dumb.wt_session = true;
    assert!(!Capabilities::detect_hyperlinks(&wt_dumb));
}

#[test]
fn truecolor_detected_from_xtversion_and_xtgettcap_rgb_tc() {
    // GH #65: XTVERSION promotes to TrueColor outside GNU screen when COLORTERM is absent.
    for reply in [
        "\x1bP>|ghostty 1.2.0\x1b\\",
        "\x1bP>|WezTerm 20240203\x1b\\",
        "\x1bP>|foot 1.18.0\x1b\\",
        "\x1bP>|XTerm(388)\x1b\\",
        "\x1bP>|iTerm2 3.5.0\x1b\\",
        "\x1bP>|tmux 3.6\x1b\\",
    ] {
        let mut caps = Capabilities::default();
        caps.apply_query_response(reply);
        assert_eq!(
            caps.color,
            ColorSupport::TrueColor,
            "XTVERSION {reply:?} must promote to TrueColor"
        );
    }

    // XTGETTCAP positive RGB (524742) and Tc (5463) replies promote to TrueColor.
    for reply in [
        "\x1bP1+r524742\x1b\\",
        "\x1bP1+r524742=38\x1b\\",
        "\x1bP1+r5463\x1b\\",
    ] {
        let mut caps = Capabilities::default();
        caps.apply_query_response(reply);
        assert_eq!(
            caps.color,
            ColorSupport::TrueColor,
            "XTGETTCAP {reply:?} must promote to TrueColor"
        );
    }

    // Negative controls: 0+r failure reply and GNU screen do not promote.
    let mut neg = Capabilities::default();
    neg.apply_query_response("\x1bP0+r524742\x1b\\");
    assert_eq!(neg.color, ColorSupport::Basic);

    let mut in_screen = Capabilities {
        color: ColorSupport::Extended,
        screen: true,
        ..Capabilities::default()
    };
    in_screen.apply_query_response("\x1bP1+r524742\x1b\\");
    assert_eq!(
        in_screen.color,
        ColorSupport::Extended,
        "GNU screen must not promote to TrueColor on XTGETTCAP"
    );

    // GH #65 probe sequence: send RGB and Tc as two separate XTGETTCAP queries
    // when truecolor is not settled, and skip Ms/RGB/Tc inside GNU screen.
    let mut basic_term = super::super::Terminal::new(Vec::<u8>::new());
    *basic_term.capabilities_mut() = Capabilities {
        color: ColorSupport::Extended,
        screen: false,
        ..Capabilities::default()
    };
    assert!(basic_term.query_capabilities().is_ok());
    let sent = String::from_utf8_lossy(&basic_term.writer).into_owned();
    assert!(sent.contains("\x1bP+q524742\x1b\\"));
    assert!(sent.contains("\x1bP+q5463\x1b\\"));
    assert!(sent.contains("\x1bP+q4d73\x1b\\"));

    let mut screen_term = super::super::Terminal::new(Vec::<u8>::new());
    *screen_term.capabilities_mut() = Capabilities {
        color: ColorSupport::Extended,
        screen: true,
        ..Capabilities::default()
    };
    assert!(screen_term.query_capabilities().is_ok());
    let screen_sent = String::from_utf8_lossy(&screen_term.writer).into_owned();
    assert!(!screen_sent.contains("\x1bP+q4d73\x1b\\"));
    assert!(!screen_sent.contains("\x1bP+q524742\x1b\\"));
    assert!(!screen_sent.contains("\x1bP+q5463\x1b\\"));
}

#[test]
fn width_method_precedence_force_mux_decrpm_xtversion_and_term_over_program() {
    // GH #61: TERM beats an inherited TERM_PROGRAM; auto-detection never selects
    // WidthMethod::Unicode (width_cjk, East Asian Ambiguous = 2).
    let rxvt_with_inherited_ghostty = EnvHints {
        term: "rxvt-unicode-256color".to_string(),
        term_program: "ghostty".to_string(),
        term_program_version: "1.3.0".to_string(),
        ..EnvHints::default()
    };
    assert_eq!(
        Capabilities::detect_width_method(&rxvt_with_inherited_ghostty),
        WidthMethod::NoZwj,
        "TERM=rxvt-unicode must beat inherited TERM_PROGRAM=ghostty"
    );

    let kitty_over_apple = EnvHints {
        term: "xterm-kitty".to_string(),
        term_program: "Apple_Terminal".to_string(),
        ..EnvHints::default()
    };
    assert_eq!(
        Capabilities::detect_width_method(&kitty_over_apple),
        WidthMethod::WcWidth,
        "TERM=xterm-kitty must beat inherited TERM_PROGRAM=Apple_Terminal"
    );

    // Multiplexer starts conservative at NoZwj; force flag beats everything.
    let mut tmux_ghostty = hints("xterm-ghostty", "ghostty");
    tmux_ghostty.tmux = true;
    assert_eq!(
        Capabilities::detect_width_method(&tmux_ghostty),
        WidthMethod::NoZwj
    );
    tmux_ghostty.force_width_method = Some(WidthMethod::WcWidth);
    assert_eq!(
        Capabilities::detect_width_method(&tmux_ghostty),
        WidthMethod::WcWidth,
        "OPENTUI_FORCE_* must override multiplexer and env heuristics"
    );

    // DECRPM 2027 beats XTVERSION regardless of arrival order on Terminal.
    let mut term = super::super::Terminal::new(Vec::<u8>::new());
    *term.capabilities_mut() = Capabilities::default();
    assert_eq!(
        term.feed_capability_input(b"\x1b[?2027;4$y\x1bP>|kitty 0.36.0\x1b\\"),
        Vec::<u8>::new()
    );
    assert_eq!(
        term.capabilities().width_method,
        WidthMethod::NoZwj,
        "DECRPM 2027 permanently-reset (4) must outrank a later kitty XTVERSION"
    );

    let mut term_supported = super::super::Terminal::new(Vec::<u8>::new());
    *term_supported.capabilities_mut() = Capabilities::default();
    assert_eq!(
        term_supported.feed_capability_input(b"\x1bP>|XTerm(388)\x1b\\\x1b[?2027;1$y"),
        Vec::<u8>::new()
    );
    assert_eq!(
        term_supported.capabilities().width_method,
        WidthMethod::WcWidth,
        "DECRPM 2027 set (1) must upgrade xterm from NoZwj to WcWidth (never CJK Unicode)"
    );

    // tmux 3.6+ -> WcWidth (mode 2027 grapheme clustering, narrow ambiguous); tmux 3.5 -> NoZwj.
    let mut tmux35 = Capabilities {
        tmux: true,
        ..Capabilities::default()
    };
    tmux35.apply_query_response("\x1bP>|tmux 3.5a\x1b\\");
    assert_eq!(tmux35.width_method, WidthMethod::NoZwj);

    let mut tmux36 = Capabilities {
        tmux: true,
        ..Capabilities::default()
    };
    tmux36.apply_query_response("\x1bP>|tmux 3.6a\x1b\\");
    assert_eq!(tmux36.width_method, WidthMethod::WcWidth);

    // GenTerm must select WcWidth (narrow ambiguous = 1), never WidthMethod::Unicode.
    let genterm = EnvHints {
        term: "xterm-256color".to_string(),
        term_program: "GenTerm".to_string(),
        term_program_version: "0.4.53".to_string(),
        genterm_env: true,
        ..EnvHints::default()
    };
    assert_eq!(
        Capabilities::detect_width_method(&genterm),
        WidthMethod::WcWidth
    );
}
