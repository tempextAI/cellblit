//! Example Launcher
//!
//! Lists and launches all Genesis example demos.
//!
//! Run with: cargo run --example `00_launcher`

fn main() {
    let examples: &[(&str, &str)] = &[
        (
            "01_hello_terminal",
            "Protected baseline — full render lifecycle",
        ),
        ("02_colors", "TrueColor, 256-color, and gradient rendering"),
        (
            "03_styles",
            "Bold, italic, underline, and combined attributes",
        ),
        (
            "04_drawing",
            "Box drawing, fills, and composition primitives",
        ),
        ("05_scissor", "Scissor clipping with nested regions"),
        ("06_opacity", "Alpha blending and opacity stacking"),
        ("07_input", "Keyboard and mouse event handling"),
        ("08_animation", "Frame-based sprite animation"),
        (
            "09_text_buffer",
            "Rope-backed text with wrapping and scrolling",
        ),
        ("11_highlighting", "Syntax highlighting with theme support"),
        ("15_dashboard", "Multi-panel dashboard layout"),
        (
            "16_layered_diorama",
            "SurfaceStack compositing with blend modes",
        ),
        ("17_markdown", "Markdown-to-terminal rendering"),
        ("18_qrcode", "QR code generation and rendering"),
        (
            "19_notifications",
            "OSC 9 notification protocol documentation",
        ),
        ("20_truncation", "Text truncation, ellipsis, and wrapping"),
        ("21_diff", "Renderer buffer-diff visualization"),
        ("22_input_debug", "Key, mouse, and paste event inspector"),
        ("23_leptos_counter", "Leptos framework adapter counter"),
        ("24_console", "Streaming console output with scrollback"),
        ("25_keymap", "Keymap registration and dispatch"),
        ("26_scroll", "Scrollable viewport with clipping"),
        ("27_text_table", "Tabular data with computed columns"),
        ("28_extmarks", "Virtual text annotations"),
        ("29_slider", "Horizontal and vertical sliders"),
        ("30_select", "Dropdown select states"),
        ("31_tabs", "Tab bar with content switching"),
        ("32_sticky_scroll", "Fixed header in a scrollable region"),
        ("33_split_footer", "Split pane with streaming footer"),
        ("34_framebuffer", "Framebuffer rendering techniques"),
        ("35_ascii_font", "ASCII font rendering"),
        ("36_nested_zindex", "Nested z-index layering"),
        ("37_relative_positioning", "Parent-relative child positions"),
        ("38_vnode_composition", "Declarative box composition"),
        ("39_sprite_particle", "Sprite particle generator"),
        ("40_hast_syntax", "HAST tree syntax highlighting"),
        ("41_focus_restore", "Focus restore after alt-tab"),
        ("42_fractal_shader", "CPU fractal shader rendering"),
        ("43_shader_cube", "CPU-shaded 3D cube"),
        ("44_text_node", "Rich text formatting tree"),
        ("45_live_state", "Reactive state driving re-render"),
        (
            "47_scrollbox_mouse",
            "ScrollView with mouse-wheel scrolling",
        ),
        ("48_split_mode", "SplitPane geometry and resize math"),
        ("49_hit_test", "FocusStack and HitRegion dispatch"),
        ("55_water_ripple", "Stateless CPU shader cursor ripple"),
        ("56_input_select_layout", "Input and select element layout"),
        ("57_mouse_interaction", "Mouse trails and clickable cells"),
        ("58_text_selection", "Mouse-drag selection across blocks"),
        ("59_text_diff", "Unified and split text diff views"),
        ("60_full_unicode", "Complex graphemes under draggable boxes"),
        ("61_links", "OSC 8 hyperlinks and inheritance"),
        ("62_markdown_code_blocks", "Custom fenced-code rendering"),
        (
            "63_wide_grapheme_overlay",
            "Overlays cutting wide graphemes",
        ),
        ("64_clipboard_paste", "OSC 52 copy and paste diagnostics"),
        ("65_terminal_title", "OSC terminal title sequences"),
        ("66_code_view", "Code viewer with gutter and diagnostics"),
        ("67_plugin_slots", "Plugin slots with deterministic order"),
        ("68_phong_scene", "CPU Phong-lit scene in half blocks"),
        ("69_golden_star", "Rotating 3D star with particles"),
        ("70_draggable_cube", "Mouse-draggable CPU-shaded cube"),
        ("71_sprite_animation", "Procedural sprite atlas sequences"),
        ("72_static_sprite", "Static sprites with scaling"),
        ("73_texture_loading", "Procedural textures and sampling"),
        ("74_physics_2d", "Hand-rolled deterministic 2D physics"),
        ("75_native_audio", "WAV mixer with groups and meters"),
        ("76_audio_capture", "Capture level meter and telemetry"),
        ("77_audio_streaming", "Streaming states with FFT spectrum"),
        (
            "78_grayscale_buffer",
            "Grayscale 1x cells and 2x supersampling",
        ),
        ("79_text_wrap", "Character and word wrapping side by side"),
        (
            "80_semantic_snapshot",
            "termctrl semantic snapshots (needs --features termctrl)",
        ),
        (
            "81_scroll_box",
            "Retained scroll box: offsets, scrollbar, sticky scroll",
        ),
        (
            "82_input_textarea",
            "Retained input field and text area: caret, selection, wrap",
        ),
        (
            "83_surface",
            "Retained SurfaceRenderable: a hand-built PNG as Kitty graphics",
        ),
        (
            "84_markdown_diagram",
            "Markdown render_node hook: a draggable diagram in place of a fence",
        ),
        (
            "85_underline_styles",
            "Curly, double, dotted, dashed and coloured underlines; overline",
        ),
        (
            "86_embedded_terminal",
            "Real shell in a retained terminal screen (needs --features terminal-embed)",
        ),
        (
            "87_image",
            "PNG, JPEG, WebP, GIF, and RGBA in a retained image (needs --features image)",
        ),
        (
            "88_selection",
            "Mouse selection across retained text: drag, double and triple click",
        ),
        (
            "89_inline_output",
            "Split-footer progress footer with completed lines in scrollback",
        ),
        (
            "90_program_status",
            "Program status reports with OSC 9;4 and notification fallbacks",
        ),
        (
            "91_report_card",
            "Stage strip and result card for command-line tools, with text and SVG forms",
        ),
        (
            "92_video",
            "Retained local H.264 video playback (needs --features video)",
        ),
        (
            "93_video_puzzle",
            "Tile puzzle from local H.264 video frames (needs --features video)",
        ),
        (
            "97_slideshow_animation",
            "Interactive 6-slide animation studio with Spring physics, half-block RGBA, CellEffect, and SurfaceStack",
        ),
        (
            "98_graphics_and_effects",
            "Procedural half-block sphere and orbital wave gallery with split-screen CellEffect and Kitty/Sixel metrics",
        ),
        ("editor", "Full interactive text editor"),
        ("hello", "Minimal buffer creation and drawing"),
        ("threaded", "Threaded renderer demonstration"),
    ];

    println!("Genesis Example Launcher");
    println!("========================");
    println!();

    for (i, (stem, desc)) in examples.iter().enumerate() {
        println!("  {:2}. {:20}  {}", i + 1, stem, desc);
    }

    println!();
    println!("Run any example with: cargo run --example <name>");
    println!("Example: cargo run --example 02_colors");
    println!();
    println!("For the showcase binary: cargo run --bin demo_showcase");
    println!("For the showcase tour:   cargo run --bin demo_showcase -- --tour");
}
