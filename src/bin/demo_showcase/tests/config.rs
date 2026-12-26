use super::super::*;
use super::super::{
    config::parse_size,
    input::{InputSource, ProbeFilter, TaggedEvent},
    primitives::Styles,
    tour::RenderPass,
};

fn args(strs: &[&str]) -> Vec<OsString> {
    strs.iter().map(|s| OsString::from(*s)).collect()
}

#[test]
fn test_default_config() {
    let result = Config::from_args(args(&["demo_showcase"]));
    let ParseResult::Config(config) = result else {
        unreachable!("Expected Config");
    };
    assert_eq!(config.fps_cap, 60);
    assert!(config.enable_mouse);
    assert!(config.use_alt_screen);
    assert!(!config.headless);
}

#[test]
fn test_fps_flag() {
    let result = Config::from_args(args(&["demo_showcase", "--fps", "30"]));
    let ParseResult::Config(config) = result else {
        unreachable!("Expected Config");
    };
    assert_eq!(config.fps_cap, 30);
}

#[test]
fn test_no_mouse_flag() {
    let result = Config::from_args(args(&["demo_showcase", "--no-mouse"]));
    let ParseResult::Config(config) = result else {
        unreachable!("Expected Config");
    };
    assert!(!config.enable_mouse);
}

#[test]
fn test_headless_flag() {
    let result = Config::from_args(args(&["demo_showcase", "--headless"]));
    let ParseResult::Config(config) = result else {
        unreachable!("Expected Config");
    };
    assert!(config.headless);
}

#[test]
fn test_headless_size() {
    let result = Config::from_args(args(&["demo_showcase", "--headless-size", "120x40"]));
    let ParseResult::Config(config) = result else {
        unreachable!("Expected Config");
    };
    assert_eq!(config.headless_size, (120, 40));
}

#[test]
fn test_headless_frames_json_flag() -> Result<(), String> {
    let ParseResult::Config(config) = Config::from_args(args(&[
        "demo_showcase",
        "--headless",
        "--headless-frames-json",
    ])) else {
        return Err("expected Config".to_string());
    };
    assert!(config.headless_frames_json);
    assert!(!config.headless_dump_json);
    let ParseResult::Config(default) = Config::from_args(args(&["demo_showcase"])) else {
        return Err("expected Config".to_string());
    };
    assert!(!default.headless_frames_json);
    Ok(())
}

#[test]
fn test_headless_check_valid() {
    for check in ["layout", "config", "palette", "hitgrid", "logs"] {
        let result = Config::from_args(args(&["demo_showcase", "--headless-check", check]));
        let ParseResult::Config(config) = result else {
            unreachable!("Expected Config for check: {check}");
        };
        assert_eq!(config.headless_check, Some(check.to_string()));
    }
}

/// Every page name `--list-sections` prints is a name `--section` accepts.
///
/// The page-by-page validation feeds the first straight into the second, so
/// a name that only one of them understands would make it skip pages while
/// still reporting success.
#[test]
fn test_section_accepts_every_listed_name() {
    for section in Section::ALL {
        let result = Config::from_args(args(&["demo_showcase", "--section", section.name()]));
        let ParseResult::Config(config) = result else {
            unreachable!("Expected Config for section: {}", section.name());
        };
        assert_eq!(config.start_section, Some(section));
    }
}

#[test]
fn test_section_ignores_case() {
    let result = Config::from_args(args(&["demo_showcase", "--section", "uNiCoDe"]));
    let ParseResult::Config(config) = result else {
        unreachable!("Expected Config");
    };
    assert_eq!(config.start_section, Some(Section::Unicode));
}

#[test]
fn test_no_section_leaves_the_default_page() {
    let result = Config::from_args(args(&["demo_showcase"]));
    let ParseResult::Config(config) = result else {
        unreachable!("Expected Config");
    };
    assert_eq!(config.start_section, None);
    assert_eq!(
        App::with_content(&config, &content::DemoContent::default()).section,
        Section::Overview
    );
}

#[test]
fn test_max_frames() {
    let result = Config::from_args(args(&["demo_showcase", "--max-frames", "100"]));
    let ParseResult::Config(config) = result else {
        unreachable!("Expected Config");
    };
    assert_eq!(config.max_frames, Some(100));
}

#[test]
fn test_parse_size() {
    assert_eq!(parse_size("80x24"), Some((80, 24)));
    assert_eq!(parse_size("120x40"), Some((120, 40)));
    assert_eq!(parse_size("invalid"), None);
    assert_eq!(parse_size("80"), None);
    assert_eq!(parse_size("0x24"), None);
}

#[test]
fn test_cap_preset() {
    let result = Config::from_args(args(&["demo_showcase", "--cap-preset", "no_mouse"]));
    let ParseResult::Config(config) = result else {
        unreachable!("Expected Config");
    };
    assert_eq!(config.cap_preset, CapPreset::NoMouse);
}

/// A preset must decide the color tier the renderer emits, not just the
/// label shown in the capability panel: `no_truecolor` still has the
/// 256-color cube, `minimal` is a 16-color terminal.
#[test]
fn cap_preset_sets_the_emitted_color_tier() {
    let tier = |preset| EffectiveCaps::compute(None, preset).color;
    assert_eq!(tier(CapPreset::Auto), ColorSupport::TrueColor);
    assert_eq!(tier(CapPreset::Ideal), ColorSupport::TrueColor);
    assert_eq!(tier(CapPreset::NoHyperlinks), ColorSupport::TrueColor);
    assert_eq!(tier(CapPreset::NoMouse), ColorSupport::TrueColor);
    assert_eq!(tier(CapPreset::NoTruecolor), ColorSupport::Extended);
    assert_eq!(tier(CapPreset::Minimal), ColorSupport::Basic);
}

/// A preset may only degrade. Claiming truecolor on a 16-color terminal
/// would send escapes the terminal cannot render.
#[test]
fn preset_never_raises_the_detected_color_tier() {
    let mut detected = Capabilities::default();
    detected.color = ColorSupport::Basic;
    let caps = EffectiveCaps::compute(Some(&detected), CapPreset::Ideal);
    assert_eq!(caps.color, ColorSupport::Basic);
    assert!(!caps.truecolor);
}

/// The renderer, not the local capability struct, decides what is emitted;
/// the preset is worthless unless it reaches the renderer's capabilities.
#[test]
fn effective_caps_are_pushed_into_the_renderer_capabilities() {
    let mut detected = Capabilities::default();
    detected.color = ColorSupport::TrueColor;
    detected.hyperlinks = true;
    detected.sync_output = true;

    let caps = EffectiveCaps::compute(Some(&detected), CapPreset::Minimal);
    let mut target = detected;
    caps.apply_to(&mut target);

    assert_eq!(target.color, ColorSupport::Basic);
    assert!(!target.hyperlinks);
    assert!(!target.sync_output);
}

// ========================================================================
// Layout Helper Tests
// ========================================================================

#[test]
fn test_rect_new() {
    let r = Rect::new(10, 20, 100, 50);
    assert_eq!(r.x, 10);
    assert_eq!(r.y, 20);
    assert_eq!(r.w, 100);
    assert_eq!(r.h, 50);
}

#[test]
fn test_rect_from_size() {
    let r = Rect::from_size(80, 24);
    assert_eq!(r.x, 0);
    assert_eq!(r.y, 0);
    assert_eq!(r.w, 80);
    assert_eq!(r.h, 24);
}

#[test]
fn test_rect_inset() {
    let r = Rect::new(0, 0, 100, 50);
    let inset = r.inset(5);
    assert_eq!(inset.x, 5);
    assert_eq!(inset.y, 5);
    assert_eq!(inset.w, 90);
    assert_eq!(inset.h, 40);
}

#[test]
fn test_rect_inset_overflow() {
    let r = Rect::new(0, 0, 10, 10);
    let inset = r.inset(10); // Would go negative
    assert_eq!(inset, Rect::new(10, 10, 0, 0));
    assert!(inset.is_empty());
    assert_eq!(r.inset(5), Rect::new(5, 5, 0, 0));
    let partial = r.inset(4);
    assert_eq!(partial, Rect::new(4, 4, 2, 2));
    assert_ne!(inset, partial);
    assert!(!partial.is_empty());
}

#[test]
fn test_rect_split_h() {
    let r = Rect::new(0, 0, 100, 50);
    let (left, right) = r.split_h(30);
    assert_eq!(left.x, 0);
    assert_eq!(left.w, 30);
    assert_eq!(right.x, 30);
    assert_eq!(right.w, 70);
    assert_eq!(left.h, 50);
    assert_eq!(right.h, 50);
}

#[test]
fn test_rect_split_h_overflow() {
    let r = Rect::new(0, 0, 50, 50);
    let (left, right) = r.split_h(100); // More than width
    assert_eq!(left, Rect::new(0, 0, 50, 50));
    assert_eq!(right, Rect::new(50, 0, 0, 50));
    assert!(right.is_empty());

    let shifted = Rect::new(10, 20, 50, 30);
    let (s_left, s_right) = shifted.split_h(100);
    assert_eq!(s_left, Rect::new(10, 20, 50, 30));
    assert_eq!(s_right, Rect::new(60, 20, 0, 30));

    let (in_left, in_right) = r.split_h(20);
    assert_eq!(in_left, Rect::new(0, 0, 20, 50));
    assert_eq!(in_right, Rect::new(20, 0, 30, 50));
    assert_ne!(left, in_left);
}

#[test]
fn test_rect_split_v() {
    let r = Rect::new(0, 0, 100, 50);
    let (top, bottom) = r.split_v(20);
    assert_eq!(top.y, 0);
    assert_eq!(top.h, 20);
    assert_eq!(bottom.y, 20);
    assert_eq!(bottom.h, 30);
    assert_eq!(top.w, 100);
    assert_eq!(bottom.w, 100);
}

#[test]
fn test_rect_clamp_to() {
    let r = Rect::new(0, 0, 100, 50);
    let clamped = r.clamp_to(60, 30);
    assert_eq!(clamped.w, 60);
    assert_eq!(clamped.h, 30);
}

#[test]
fn test_rect_is_empty() {
    assert!(Rect::new(0, 0, 0, 10).is_empty());
    assert!(Rect::new(0, 0, 10, 0).is_empty());
    assert!(!Rect::new(0, 0, 10, 10).is_empty());
}

#[test]
fn test_rect_right_bottom() {
    let r = Rect::new(10, 20, 30, 40);
    assert_eq!(r.right(), 40);
    assert_eq!(r.bottom(), 60);
}

#[test]
fn test_layout_mode_full() {
    assert_eq!(LayoutMode::from_size(80, 24), LayoutMode::Full);
    assert_eq!(LayoutMode::from_size(120, 40), LayoutMode::Full);
}

#[test]
fn test_layout_mode_compact() {
    assert_eq!(LayoutMode::from_size(79, 24), LayoutMode::Compact);
    assert_eq!(LayoutMode::from_size(80, 23), LayoutMode::Compact);
    assert_eq!(LayoutMode::from_size(60, 16), LayoutMode::Compact);
}

#[test]
fn test_layout_mode_minimal() {
    assert_eq!(LayoutMode::from_size(59, 16), LayoutMode::Minimal);
    assert_eq!(LayoutMode::from_size(60, 15), LayoutMode::Minimal);
    assert_eq!(LayoutMode::from_size(40, 12), LayoutMode::Minimal);
}

#[test]
fn test_layout_mode_too_small() {
    assert_eq!(LayoutMode::from_size(39, 12), LayoutMode::TooSmall);
    assert_eq!(LayoutMode::from_size(40, 11), LayoutMode::TooSmall);
    assert_eq!(LayoutMode::from_size(20, 10), LayoutMode::TooSmall);
}

#[test]
fn test_panel_layout_full() {
    let layout = PanelLayout::compute(100, 30);
    assert_eq!(layout.mode, LayoutMode::Full);
    assert_eq!(layout.top_bar.h, 1);
    assert_eq!(layout.status_bar.h, 1);
    assert_eq!(layout.sidebar.w, layout::SIDEBAR_WIDTH_FULL);
    assert!(!layout.preview.is_empty());
    // Logs panel should be present in full layout
    assert!(!layout.logs.is_empty());
    assert!(layout.logs.h >= layout::LOGS_HEIGHT_FULL.min(layout.main_area.h / 3));
}

#[test]
fn test_panel_layout_compact() {
    let layout = PanelLayout::compute(70, 20);
    assert_eq!(layout.mode, LayoutMode::Compact);
    assert_eq!(layout.sidebar.w, layout::SIDEBAR_WIDTH_COMPACT);
    assert!(layout.preview.is_empty()); // No preview in compact mode
    // Logs panel should be present in compact layout
    assert!(!layout.logs.is_empty());
    assert!(layout.logs.h >= layout::LOGS_HEIGHT_COMPACT.min(layout.main_area.h / 3));
}

#[test]
fn test_panel_layout_minimal() {
    let layout = PanelLayout::compute(50, 14);
    assert_eq!(layout.mode, LayoutMode::Minimal);
    assert_eq!(layout.sidebar.w, 0); // No sidebar in minimal mode
}

#[test]
fn test_panel_layout_too_small() {
    let layout = PanelLayout::compute(30, 10);
    assert_eq!(layout.mode, LayoutMode::TooSmall);
}

// ========================================================================
// Theme Tests
// ========================================================================

#[test]
fn test_theme_synthwave() {
    let theme = Theme::synthwave();
    // Verify all color tokens have valid alpha.
    assert!(theme.bg0.a > 0.0);
    assert!(theme.bg1.a > 0.0);
    assert!(theme.bg2.a > 0.0);
    assert!(theme.fg0.a > 0.0);
    assert!(theme.fg1.a > 0.0);
    assert!(theme.fg2.a > 0.0);
    assert!(theme.accent_primary.a > 0.0);
    assert!(theme.accent_secondary.a > 0.0);
    assert!(theme.selection_bg.a > 0.0);
    assert!(theme.focus_border.a > 0.0);
}

#[test]
fn test_theme_paper_light() {
    let theme = Theme::paper_light();
    assert!(theme.bg0.a > 0.0);
    assert!(theme.fg0.a > 0.0);
    // Light theme should have bright backgrounds
    assert!(theme.bg0.r > 0.9);
}

#[test]
fn test_theme_solarized() {
    let theme = Theme::solarized();
    assert!(theme.bg0.a > 0.0);
    assert!(theme.fg0.a > 0.0);
    // Solarized has characteristic dark blue-green background
    assert!(theme.bg0.b > theme.bg0.r);
}

#[test]
fn test_theme_high_contrast() {
    let theme = Theme::high_contrast();
    assert!(theme.bg0.a > 0.0);
    assert!(theme.fg0.a > 0.0);
    // High contrast has black background, white foreground
    assert!(theme.bg0.r < 0.01);
    assert!(theme.fg0.r > 0.99);
}

#[test]
fn test_ui_theme_next() {
    assert_eq!(UiTheme::SynthwaveDark.next(), UiTheme::PaperLight);
    assert_eq!(UiTheme::PaperLight.next(), UiTheme::Solarized);
    assert_eq!(UiTheme::Solarized.next(), UiTheme::HighContrast);
    assert_eq!(UiTheme::HighContrast.next(), UiTheme::SynthwaveDark);
}

#[test]
fn test_ui_theme_is_dark() {
    assert!(UiTheme::SynthwaveDark.is_dark());
    assert!(!UiTheme::PaperLight.is_dark());
    assert!(UiTheme::Solarized.is_dark());
    assert!(UiTheme::HighContrast.is_dark());
}

#[test]
fn test_ui_theme_tokens() {
    // All themes should produce valid tokens
    for theme in UiTheme::ALL {
        let tokens = theme.tokens();
        assert!(tokens.bg0.a > 0.0);
        assert!(tokens.fg0.a > 0.0);
    }
}

#[test]
fn test_ui_theme_name() {
    assert_eq!(UiTheme::SynthwaveDark.name(), "Synthwave");
    assert_eq!(UiTheme::PaperLight.name(), "Paper");
    assert_eq!(UiTheme::Solarized.name(), "Solarized");
    assert_eq!(UiTheme::HighContrast.name(), "High Contrast");
}

#[test]
fn test_theme_lerp() {
    let black = Rgba::BLACK;
    let white = Rgba::WHITE;
    let mid = Theme::lerp(black, white, 0.5);
    assert!((mid.r - 0.5).abs() < 0.01);
    assert!((mid.g - 0.5).abs() < 0.01);
    assert!((mid.b - 0.5).abs() < 0.01);
}

#[test]
fn test_theme_gradient() {
    let start = Rgba::BLACK;
    let end = Rgba::WHITE;
    let colors: Vec<_> = Theme::gradient(start, end, 5).collect();
    assert_eq!(colors.len(), 5);
    // First should be start, last should be end
    assert!(colors[0].r < 0.01);
    assert!(colors[4].r > 0.99);
}

#[test]
fn test_styles_header() {
    let theme = Theme::synthwave();
    let style = Styles::header(&theme);
    assert_eq!(style.fg, Some(theme.fg0));
    assert_eq!(style.bg, Some(theme.bg1));
}

#[test]
fn test_styles_selection() {
    let theme = Theme::synthwave();
    let style = Styles::selection(&theme);
    assert_eq!(style.bg, Some(theme.selection_bg));
}

// ========================================================================
// Render Pass Tests
// ========================================================================

#[test]
fn test_render_pass_order() {
    // Verify render passes are in correct order.
    assert_eq!(RenderPass::Background as u8, 0);
    assert_eq!(RenderPass::Chrome as u8, 1);
    assert_eq!(RenderPass::Panels as u8, 2);
    assert_eq!(RenderPass::Overlays as u8, 3);
    assert_eq!(RenderPass::Toasts as u8, 4);
    assert_eq!(RenderPass::Debug as u8, 5);
}

#[test]
fn test_render_pass_all() {
    assert_eq!(RenderPass::ALL.len(), 6);
    assert_eq!(RenderPass::ALL[0], RenderPass::Background);
    assert_eq!(RenderPass::ALL[5], RenderPass::Debug);
}

// ========================================================================
// Input Pump Tests
// ========================================================================

#[test]
fn test_input_pump_inject_synthetic() {
    let mut pump = InputPump::new();
    let event = Event::Key(opentui::input::KeyEvent::char('a'));
    pump.inject_synthetic(event);
    assert_eq!(pump.pending_synthetic_len(), 1);
}

#[test]
fn test_input_pump_clear() {
    let mut pump = InputPump::new();
    let mut events = Vec::new();
    pump.ingest(b"\x1b", &mut events);
    assert_eq!(pump.pending_bytes(), b"\x1b");
    pump.clear();
    assert!(
        pump.pending_bytes().is_empty(),
        "expected empty, got {:?}",
        pump.pending_bytes()
    );
}

/// Stand-in for the renderer's filter, built on the same scanner the
/// renderer uses, so the pump is exercised against real probe-reply
/// recognition without opening a terminal.
struct ScannerFilter(opentui::terminal::CapabilityQueryState);

impl ProbeFilter for ScannerFilter {
    fn filter_input(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.0.feed(bytes).passthrough
    }

    fn take_pending_input(&mut self) -> Vec<u8> {
        self.0.take_pending()
    }
}

/// Upstream #1034: a probe reply arriving between keystrokes was parsed as
/// input and, after teardown, ran on the shell prompt. The keystrokes
/// around the reply must still become events; the reply must not.
#[test]
fn test_input_pump_keeps_probe_replies_out_of_the_event_stream() {
    let mut filter = ScannerFilter(opentui::terminal::CapabilityQueryState::new());
    let mut pump = InputPump::new();
    let mut events = Vec::new();

    // One read, as a terminal delivers it: "a", a DA1 reply, Up, "b".
    let application_input = filter.filter_input(b"a\x1b[?62;4c\x1b[Ab");
    pump.ingest(&application_input, &mut events);

    let keys: Vec<KeyCode> = events
        .iter()
        .filter_map(|tagged| match &tagged.event {
            Event::Key(key) => Some(key.code),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![KeyCode::Char('a'), KeyCode::Up, KeyCode::Char('b')],
        "the DA1 reply must not appear as events, and must not swallow the keys around it"
    );
    assert!(
        pump.pending_bytes().is_empty(),
        "no probe-reply bytes may be left waiting in the parser accumulator"
    );
}

/// A lone `ESC` is indistinguishable from the start of a probe reply, so
/// the filter holds it. A poll that reads nothing must hand it back, or
/// the key never reaches the parser.
#[test]
fn test_input_pump_ingests_input_released_on_a_read_timeout() {
    let mut filter = ScannerFilter(opentui::terminal::CapabilityQueryState::new());
    let mut pump = InputPump::new();
    let mut events = Vec::new();

    assert!(
        filter.filter_input(b"\x1b").is_empty(),
        "a lone ESC is held while it could still become a probe reply"
    );

    let released = filter.take_pending_input();
    assert_eq!(released, b"\x1b");
    pump.ingest(&released, &mut events);

    // `InputParser` reports Incomplete for a lone ESC, so the byte waits in
    // the accumulator for the next read rather than becoming an event here.
    // What matters is that the filter no longer holds it.
    assert_eq!(pump.pending_bytes(), b"\x1b");
    assert!(
        filter.take_pending_input().is_empty(),
        "expected an empty value"
    );
}

#[test]
fn test_tagged_event_real() {
    let event = Event::Key(opentui::input::KeyEvent::char('x'));
    let tagged = TaggedEvent::real(event);
    assert_eq!(tagged.source, InputSource::Real);
}

#[test]
fn test_tagged_event_synthetic() {
    let event = Event::Key(opentui::input::KeyEvent::char('y'));
    let tagged = TaggedEvent::synthetic(event);
    assert_eq!(tagged.source, InputSource::Synthetic);
}

#[test]
fn test_input_source_equality() {
    let real = TaggedEvent::real(Event::Key(opentui::input::KeyEvent::char('a'))).source;
    let synthetic = TaggedEvent::synthetic(Event::Key(opentui::input::KeyEvent::char('b'))).source;
    assert_eq!(real, InputSource::Real);
    assert_eq!(synthetic, InputSource::Synthetic);
    assert_ne!(real, synthetic);
}

// ========================================================================
// State Machine Tests
// ========================================================================

#[test]
fn test_focus_cycle() {
    assert_eq!(Focus::Sidebar.next(), Focus::Editor);
    assert_eq!(Focus::Editor.next(), Focus::Preview);
    assert_eq!(Focus::Preview.next(), Focus::Logs);
    assert_eq!(Focus::Logs.next(), Focus::Sidebar);
}

#[test]
fn test_focus_cycle_backward() {
    assert_eq!(Focus::Sidebar.prev(), Focus::Logs);
    assert_eq!(Focus::Editor.prev(), Focus::Sidebar);
    assert_eq!(Focus::Preview.prev(), Focus::Editor);
    assert_eq!(Focus::Logs.prev(), Focus::Preview);
}

#[test]
fn test_section_from_index() {
    assert_eq!(Section::from_index(0), Some(Section::Overview));
    assert_eq!(Section::from_index(5), Some(Section::Performance));
    assert_eq!(Section::from_index(6), Some(Section::Drawing));
    assert_eq!(Section::from_index(11), Some(Section::Animations));
    assert_eq!(Section::from_index(12), None);
}

#[test]
fn test_section_name() {
    assert_eq!(Section::Overview.name(), "Overview");
    assert_eq!(Section::Performance.name(), "Performance");
    assert_eq!(Section::Drawing.name(), "Drawing");
    assert_eq!(Section::Animations.name(), "Animations");
}

#[test]
fn test_app_default() {
    let app = App::default();
    assert_eq!(app.mode, AppMode::Normal);
    assert_eq!(app.focus, Focus::Sidebar);
    assert_eq!(app.section, Section::Overview);
    assert!(!app.paused);
    assert!(!app.should_quit);
}

#[test]
fn test_app_new_tour_mode() {
    let config = Config {
        start_in_tour: true,
        ..Default::default()
    };
    let app = App::new(&config);
    assert_eq!(app.mode, AppMode::Tour);
}

#[test]
fn test_exit_after_tour() {
    // Test that --exit-after-tour causes app to quit when tour completes
    let config = Config {
        start_in_tour: true,
        exit_after_tour: true,
        ..Default::default()
    };
    let mut app = App::new(&config);
    assert_eq!(app.mode, AppMode::Tour);
    assert!(!app.should_quit);

    // Verify tour runner has exit_on_complete set
    assert!(app.tour_runner.as_ref().is_some_and(|r| r.exit_on_complete));

    // Advance through all tour steps
    let total_steps = app.tour_total;
    for _ in 0..total_steps {
        // Manually advance to next step
        let current_t = app.clock.t;
        if let Some(runner) = app.tour_runner.as_mut() {
            let completed = runner.next_step(current_t);
            if completed && runner.exit_on_complete {
                app.should_quit = true;
                app.exit_reason = ExitReason::TourComplete;
            }
        }
    }

    // After completing all steps, app should be marked for quit
    assert!(app.should_quit);
    assert_eq!(app.exit_reason, ExitReason::TourComplete);
}

#[test]
fn test_app_mode_name() {
    let mut app = App::default();
    assert_eq!(app.mode_name(), "Normal");
    app.mode = AppMode::Help;
    assert_eq!(app.mode_name(), "Help");
    app.mode = AppMode::CommandPalette;
    assert_eq!(app.mode_name(), "Palette");
    app.mode = AppMode::Tour;
    assert_eq!(app.mode_name(), "Tour");
}

#[test]
fn test_app_focus_name() {
    let mut app = App::default();
    assert_eq!(app.focus_name(), "Sidebar");
    app.focus = Focus::Editor;
    assert_eq!(app.focus_name(), "Editor");
}

#[test]
fn test_app_tick() {
    let mut app = App::default();
    assert_eq!(app.frame_count, 0);
    app.tick();
    assert_eq!(app.frame_count, 1);
    app.tick();
    assert_eq!(app.frame_count, 2);
}

#[test]
fn test_app_max_frames() {
    let config = Config {
        max_frames: Some(5),
        ..Default::default()
    };
    let mut app = App::new(&config);

    for _ in 0..4 {
        app.tick();
        assert!(!app.should_quit);
        assert_eq!(app.exit_reason, ExitReason::UserQuit);
    }
    app.tick();
    assert!(app.should_quit);
    assert_eq!(app.exit_reason, ExitReason::MaxFrames);
}

#[test]
fn test_action_toggle_help() {
    let mut app = App::default();
    assert_eq!(app.mode, AppMode::Normal);

    app.apply_action(&Action::ToggleHelp);
    assert_eq!(app.mode, AppMode::Help);

    app.apply_action(&Action::ToggleHelp);
    assert_eq!(app.mode, AppMode::Normal);
}

#[test]
fn test_action_cycle_focus() {
    let mut app = App::default();
    assert_eq!(app.focus, Focus::Sidebar);

    app.apply_action(&Action::CycleFocusForward);
    assert_eq!(app.focus, Focus::Editor);

    app.apply_action(&Action::CycleFocusBackward);
    assert_eq!(app.focus, Focus::Sidebar);
}

#[test]
fn test_action_navigate_section() {
    let mut app = App::default();
    assert_eq!(app.section, Section::Overview);

    app.apply_action(&Action::NavigateSection(Section::Editor));
    assert_eq!(app.section, Section::Editor);
}
