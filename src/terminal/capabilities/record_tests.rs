use super::{
    Capabilities, ColorScheme, ColorSupport, DebugOverlayCorner, ImageRenderProtocol,
    TerminalCapabilities, TerminalCapabilityState, TerminalInfo, TerminalMultiplexer, ThemeMode,
    width_method_from_upstream_name, width_method_upstream_name,
};
use crate::terminal::{
    ActiveProbe, ExpectedReply, Osc52Support, TerminalProfile, TerminalResponse, graphics,
};
use crate::unicode::WidthMethod;
use std::time::{Duration, Instant};

#[test]
fn theme_mode_and_color_scheme_boundary_round_trip() {
    assert_eq!(ThemeMode::Dark.as_upstream_name(), "dark");
    assert_eq!(ThemeMode::Light.as_upstream_name(), "light");
    assert_eq!(ThemeMode::from_upstream_name("dark"), Some(ThemeMode::Dark));
    assert_eq!(
        ThemeMode::from_upstream_name("light"),
        Some(ThemeMode::Light)
    );
    assert_eq!(ColorScheme::from(ThemeMode::Dark), ColorScheme::Dark);
    assert_eq!(ColorScheme::from(ThemeMode::Light), ColorScheme::Light);
    assert_eq!(ColorScheme::Dark.theme_mode(), Some(ThemeMode::Dark));
    assert_eq!(ColorScheme::Light.theme_mode(), Some(ThemeMode::Light));
    assert_eq!(ColorScheme::Dark.as_upstream_name(), Some("dark"));
    assert_eq!(ColorScheme::Light.as_upstream_name(), Some("light"));
    assert_eq!(
        ColorScheme::from_upstream_name("dark"),
        Some(ColorScheme::Dark)
    );
    assert_eq!(
        ColorScheme::from_upstream_name("light"),
        Some(ColorScheme::Light)
    );

    // Negative controls: unknown state and invalid strings must never guess.
    assert_eq!(ColorScheme::Unknown.theme_mode(), None);
    assert_eq!(ColorScheme::Unknown.as_upstream_name(), None);
    assert_eq!(ThemeMode::from_upstream_name("unknown"), None);
    assert_eq!(ThemeMode::from_upstream_name("DARK"), None);
    assert_eq!(ThemeMode::from_upstream_name(""), None);
    assert_eq!(ColorScheme::from_upstream_name("system"), None);
}

#[test]
fn debug_overlay_corner_values_and_names() {
    assert_eq!(DebugOverlayCorner::default(), DebugOverlayCorner::TopLeft);

    let all = [
        (DebugOverlayCorner::TopLeft, 0_u8, "topLeft", "top-left"),
        (DebugOverlayCorner::TopRight, 1_u8, "topRight", "top-right"),
        (
            DebugOverlayCorner::BottomLeft,
            2_u8,
            "bottomLeft",
            "bottom-left",
        ),
        (
            DebugOverlayCorner::BottomRight,
            3_u8,
            "bottomRight",
            "bottom-right",
        ),
    ];

    for (corner, numeric, camel, kebab) in all {
        assert_eq!(corner.value(), numeric);
        assert_eq!(DebugOverlayCorner::from_value(numeric), Some(corner));
        assert_eq!(corner.as_upstream_name(), camel);
        assert_eq!(DebugOverlayCorner::from_upstream_name(camel), Some(corner));
        assert_eq!(DebugOverlayCorner::from_upstream_name(kebab), Some(corner));
    }

    // Negative controls: out-of-range discriminants and unknown names fail cleanly.
    assert_eq!(DebugOverlayCorner::from_value(4), None);
    assert_eq!(DebugOverlayCorner::from_value(u8::MAX), None);
    assert_eq!(DebugOverlayCorner::from_upstream_name("center"), None);
    assert_eq!(DebugOverlayCorner::from_upstream_name("top_left"), None);
    assert_eq!(DebugOverlayCorner::from_upstream_name(""), None);
}

#[test]
fn terminal_multiplexer_names_and_capabilities_precedence() {
    assert_eq!(TerminalMultiplexer::default(), TerminalMultiplexer::None);

    let all = [
        (TerminalMultiplexer::None, "none"),
        (TerminalMultiplexer::Tmux, "tmux"),
        (TerminalMultiplexer::Screen, "screen"),
        (TerminalMultiplexer::Zellij, "zellij"),
        (TerminalMultiplexer::Unknown, "unknown"),
    ];
    for (mux, name) in all {
        assert_eq!(mux.as_upstream_name(), name);
        assert_eq!(TerminalMultiplexer::from_upstream_name(name), Some(mux));
    }

    // Negative controls for invalid multiplexer strings.
    assert_eq!(TerminalMultiplexer::from_upstream_name("byobu"), None);
    assert_eq!(TerminalMultiplexer::from_upstream_name("TMUX"), None);
    assert_eq!(TerminalMultiplexer::from_upstream_name(""), None);

    let plain = Capabilities::default();
    assert_eq!(plain.multiplexer(), TerminalMultiplexer::None);

    let screen = Capabilities {
        screen: true,
        ..Capabilities::default()
    };
    assert_eq!(screen.multiplexer(), TerminalMultiplexer::Screen);

    let zellij_over_screen = Capabilities {
        zellij: true,
        screen: true,
        ..Capabilities::default()
    };
    assert_eq!(
        zellij_over_screen.multiplexer(),
        TerminalMultiplexer::Zellij
    );

    let tmux_over_all = Capabilities {
        tmux: true,
        zellij: true,
        screen: true,
        ..Capabilities::default()
    };
    assert_eq!(tmux_over_all.multiplexer(), TerminalMultiplexer::Tmux);
}

#[test]
fn capability_state_conversions_and_tri_state_sync() {
    assert_eq!(
        TerminalCapabilityState::default(),
        TerminalCapabilityState::Unknown
    );
    assert_eq!(
        TerminalCapabilityState::Unknown.as_upstream_name(),
        "unknown"
    );
    assert_eq!(
        TerminalCapabilityState::Supported.as_upstream_name(),
        "supported"
    );
    assert_eq!(
        TerminalCapabilityState::Unsupported.as_upstream_name(),
        "unsupported"
    );
    assert_eq!(
        TerminalCapabilityState::from_upstream_name("unknown"),
        Some(TerminalCapabilityState::Unknown)
    );
    assert_eq!(
        TerminalCapabilityState::from_upstream_name("supported"),
        Some(TerminalCapabilityState::Supported)
    );
    assert_eq!(
        TerminalCapabilityState::from_upstream_name("unsupported"),
        Some(TerminalCapabilityState::Unsupported)
    );
    assert_eq!(TerminalCapabilityState::from_upstream_name("maybe"), None);
    assert_eq!(TerminalCapabilityState::from_upstream_name(""), None);

    // Round-trip with Osc52Support.
    for (osc52, state) in [
        (Osc52Support::Unknown, TerminalCapabilityState::Unknown),
        (Osc52Support::Supported, TerminalCapabilityState::Supported),
        (
            Osc52Support::Unsupported,
            TerminalCapabilityState::Unsupported,
        ),
    ] {
        assert_eq!(TerminalCapabilityState::from(osc52), state);
        assert_eq!(Osc52Support::from(state), osc52);
    }

    // Default capabilities: sync and osc52 are Unknown; hyperlinks is Unsupported.
    let mut caps = Capabilities::default();
    assert_eq!(
        caps.capability_state("sync"),
        TerminalCapabilityState::Unknown
    );
    assert_eq!(
        caps.capability_state("osc52"),
        TerminalCapabilityState::Unknown
    );
    assert_eq!(
        caps.capability_state("hyperlinks"),
        TerminalCapabilityState::Unsupported
    );
    assert_eq!(
        caps.capability_state("rgb"),
        TerminalCapabilityState::Unsupported
    );
    assert_eq!(
        caps.capability_state("nonexistent_capability"),
        TerminalCapabilityState::Unknown
    );
    assert_eq!(caps.capability_state(""), TerminalCapabilityState::Unknown);

    // Explicit DECRPM 2026 denial transitions sync from Unknown -> Unsupported.
    caps.apply_query_response("\x1b[?2026;4$y");
    assert_eq!(
        caps.capability_state("sync"),
        TerminalCapabilityState::Unsupported
    );
    assert_eq!(
        caps.capability_state("sync_output"),
        TerminalCapabilityState::Unsupported
    );

    // Explicit DECRPM 2026 confirmation transitions sync to Supported.
    caps.apply_query_response("\x1b[?2026;2$y");
    assert_eq!(
        caps.capability_state("sync"),
        TerminalCapabilityState::Supported
    );

    caps.color = ColorSupport::TrueColor;
    caps.osc52 = true;
    caps.focus = true;
    assert_eq!(
        caps.capability_state("rgb"),
        TerminalCapabilityState::Supported
    );
    assert_eq!(
        caps.capability_state("ansi256"),
        TerminalCapabilityState::Supported
    );
    assert_eq!(
        caps.capability_state("osc52"),
        TerminalCapabilityState::Supported
    );
    assert_eq!(
        caps.capability_state("focus_tracking"),
        TerminalCapabilityState::Supported
    );
}

#[test]
fn image_render_protocol_names_encoder_mapping_and_selection() {
    assert_eq!(ImageRenderProtocol::default(), ImageRenderProtocol::None);

    let all = [
        (ImageRenderProtocol::None, "none", None),
        (ImageRenderProtocol::HalfBlock, "halfblock", None),
        (
            ImageRenderProtocol::Kitty,
            "kitty",
            Some(graphics::Protocol::Kitty),
        ),
        (
            ImageRenderProtocol::Sixel,
            "sixel",
            Some(graphics::Protocol::Sixel),
        ),
        (
            ImageRenderProtocol::ITerm2,
            "iterm2",
            Some(graphics::Protocol::Iterm2),
        ),
    ];
    for (protocol, name, graphics_proto) in all {
        assert_eq!(protocol.as_upstream_name(), name);
        assert_eq!(
            ImageRenderProtocol::from_upstream_name(name),
            Some(protocol)
        );
        assert_eq!(protocol.to_graphics_protocol(), graphics_proto);
        if let Some(gp) = graphics_proto {
            assert_eq!(ImageRenderProtocol::from(gp), protocol);
        }
    }
    assert_eq!(
        ImageRenderProtocol::from_upstream_name("blocks"),
        Some(ImageRenderProtocol::HalfBlock)
    );
    assert_eq!(
        ImageRenderProtocol::from_upstream_name("half-block"),
        Some(ImageRenderProtocol::HalfBlock)
    );

    // Negative controls for invalid protocol names.
    assert_eq!(ImageRenderProtocol::from_upstream_name("ascii"), None);
    assert_eq!(ImageRenderProtocol::from_upstream_name("KITTY"), None);
    assert_eq!(ImageRenderProtocol::from_upstream_name(""), None);

    // Capability selection order: Kitty > Sixel > ITerm2 > HalfBlock > None.
    let basic = Capabilities::default();
    assert_eq!(basic.image_render_protocol(), ImageRenderProtocol::None);

    let unicode_only = Capabilities {
        unicode: true,
        ..Capabilities::default()
    };
    assert_eq!(
        unicode_only.image_render_protocol(),
        ImageRenderProtocol::HalfBlock
    );

    let iterm2 = Capabilities {
        iterm2_images: true,
        unicode: true,
        ..Capabilities::default()
    };
    assert_eq!(iterm2.image_render_protocol(), ImageRenderProtocol::ITerm2);

    let sixel = Capabilities {
        sixel: true,
        iterm2_images: true,
        unicode: true,
        ..Capabilities::default()
    };
    assert_eq!(sixel.image_render_protocol(), ImageRenderProtocol::Sixel);

    let kitty = Capabilities {
        kitty_graphics: true,
        sixel: true,
        iterm2_images: true,
        unicode: true,
        ..Capabilities::default()
    };
    assert_eq!(kitty.image_render_protocol(), ImageRenderProtocol::Kitty);

    // Negative control: tmux suppresses direct graphics protocols back to HalfBlock.
    let kitty_in_tmux = Capabilities {
        tmux: true,
        ..kitty
    };
    assert_eq!(
        kitty_in_tmux.image_render_protocol(),
        ImageRenderProtocol::HalfBlock
    );
}

#[test]
fn width_method_upstream_name_round_trip() {
    let all = [
        (WidthMethod::WcWidth, "wcwidth"),
        (WidthMethod::Unicode, "unicode"),
        (WidthMethod::UnicodeWide, "unicode-wide"),
        (WidthMethod::NoZwj, "no-zwj"),
    ];
    for (method, name) in all {
        assert_eq!(width_method_upstream_name(method), name);
        assert_eq!(width_method_from_upstream_name(name), Some(method));
    }
    assert_eq!(
        width_method_from_upstream_name("no_zwj"),
        Some(WidthMethod::NoZwj)
    );

    // Negative controls for invalid width method strings.
    assert_eq!(width_method_from_upstream_name("utf8"), None);
    assert_eq!(width_method_from_upstream_name("UNICODE"), None);
    assert_eq!(width_method_from_upstream_name(""), None);
}

#[test]
fn terminal_info_and_terminal_capabilities_conversion() {
    // UTF-8 safe bounding on oversized names and versions.
    let long_name = "é".repeat(40); // 80 bytes > 64-byte cap
    let long_ver = "9".repeat(50); // 50 bytes > 32-byte cap
    let bounded = TerminalInfo::new(&long_name, &long_ver, true);
    let bounded_name_len = bounded.name.len();
    assert!(
        bounded_name_len <= 64,
        "name must be bounded to 64 bytes, got {bounded_name_len}"
    );
    assert_eq!(bounded.version.len(), 32);
    assert!(
        bounded.from_xtversion,
        "from_xtversion flag must be preserved"
    );

    // Negative control: empty XTVERSION reply produces default with from_xtversion=false.
    let empty_reply = TerminalInfo::from_xtversion_reply("   ", "1.0");
    assert_eq!(empty_reply, TerminalInfo::default());
    assert!(
        !empty_reply.from_xtversion,
        "empty XTVERSION name must not claim from_xtversion"
    );

    // Named vs probed TerminalProfile conversion.
    let named_profile = TerminalProfile::named("WezTerm 20240203");
    let named_info = TerminalInfo::from_profile(&named_profile);
    assert_eq!(named_info.name, "WezTerm");
    assert_eq!(named_info.version, "20240203");
    assert!(
        !named_info.from_xtversion,
        "ProfileContext::Named must not set from_xtversion"
    );

    let now = Instant::now();
    let mut probe = ActiveProbe::open(
        &[ExpectedReply::TerminalVersion],
        now + Duration::from_secs(1),
    );
    let mut probed_profile = TerminalProfile::unknown();
    probed_profile.apply_correlated(
        &TerminalResponse::XtVersion {
            name: "kitty".to_owned(),
            version: "0.40.1".to_owned(),
        },
        &mut probe,
        now,
    );
    let probed_info = TerminalInfo::from_profile(&probed_profile);
    assert_eq!(probed_info.name, "kitty");
    assert_eq!(probed_info.version, "0.40.1");
    assert!(
        probed_info.from_xtversion,
        "probed XTVERSION profile must set from_xtversion"
    );

    // Capabilities -> TerminalCapabilities conversion.
    let caps = Capabilities {
        color: ColorSupport::TrueColor,
        unicode: true,
        width_method: WidthMethod::UnicodeWide,
        hyperlinks: true,
        sync_output: true,
        focus: true,
        bracketed_paste: true,
        kitty_keyboard: true,
        kitty_graphics: true,
        sgr_pixels: true,
        color_scheme_updates: true,
        explicit_width: true,
        scaled_text: true,
        osc52: true,
        remote: true,
        notifications: true,
        explicit_cursor_positioning: true,
        term_name: Some("xterm-ghostty".to_owned()),
        ..Capabilities::default()
    };
    let record = caps.to_terminal_capabilities();
    assert_eq!(record, TerminalCapabilities::from(&caps));
    assert!(record.rgb, "TrueColor must map to rgb=true");
    assert!(record.ansi256, "TrueColor must map to ansi256=true");
    assert_eq!(record.unicode, WidthMethod::UnicodeWide);
    assert!(record.focus_tracking, "focus must map to focus_tracking");
    assert!(record.sync, "sync_output must map to sync");
    assert!(record.remote, "remote flag must carry over");
    assert_eq!(record.osc52_support, TerminalCapabilityState::Supported);
    assert_eq!(record.multiplexer, TerminalMultiplexer::None);
    assert_eq!(record.image_protocol, ImageRenderProtocol::Kitty);
    assert_eq!(record.terminal.name, "xterm-ghostty");
    assert!(
        !record.terminal.from_xtversion,
        "term_name from Capabilities must not claim from_xtversion"
    );

    let refined = record
        .with_osc52_support(TerminalCapabilityState::Unsupported)
        .with_terminal_info(probed_info);
    assert_eq!(refined.osc52_support, TerminalCapabilityState::Unsupported);
    assert_eq!(refined.terminal.name, "kitty");
    assert!(
        refined.terminal.from_xtversion,
        "refined info keeps from_xtversion"
    );
}
