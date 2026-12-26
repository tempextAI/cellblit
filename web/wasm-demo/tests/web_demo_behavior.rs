//! Behavioral tests for the `cellblit` WebAssembly browser demo.

use std::path::Path;

use cellblit_web_demo::WebDemo;

fn has_external_runtime_asset(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    for attr in [
        "src=\"http://",
        "src=\"https://",
        "href=\"http://",
        "href=\"https://",
    ] {
        if lower.contains(attr) {
            return true;
        }
    }
    false
}

#[test]
fn t1_init_emits_truecolor_ansi_and_diff_skips_unchanged_frames() -> Result<(), String> {
    let mut demo = WebDemo::new(100, 30);
    let initial = demo.ansi_output().to_vec();
    let initial_str = std::str::from_utf8(&initial)
        .map_err(|err| format!("initial ANSI output is not valid UTF-8: {err}"))?;

    assert!(
        !initial.is_empty(),
        "initial render must emit non-empty ANSI bytes"
    );
    assert!(
        initial_str.contains("\x1b[?2026h") && initial_str.contains("\x1b[?2026l"),
        "output must wrap frames in synchronized-output markers"
    );
    assert!(
        initial_str.contains("\x1b[38;2;") && initial_str.contains("\x1b[48;2;"),
        "Scene 1 Phong render must emit 24-bit truecolor foreground and background SGR"
    );
    assert!(
        initial_str.contains('▀'),
        "Scene 1 Phong render must rasterize half-block pixels"
    );
    assert!(
        demo.last_diff_cells() > 0,
        "initial full frame must report drawn cells"
    );

    // Negative control: while paused, ticking produces zero changed cells and zero ANSI bytes.
    demo.toggle_pause();
    assert!(demo.is_paused());
    demo.tick(33.0);
    assert_eq!(
        demo.last_diff_cells(),
        0,
        "paused steady-state tick must diff to 0 changed cells"
    );
    assert!(
        demo.ansi_output().is_empty(),
        "paused steady-state tick must emit 0 ANSI bytes"
    );

    // Unpause and tick: animation advances and diff stream stays smaller than a full repaint.
    demo.toggle_pause();
    assert!(!demo.is_paused());
    let before_frame = demo.frame_count();
    demo.tick(50.0);
    assert!(
        demo.frame_count() > before_frame,
        "active tick must advance frame counter"
    );
    assert!(
        demo.last_diff_cells() > 0 && !demo.ansi_output().is_empty(),
        "animated tick must emit updated ANSI diff"
    );
    assert!(
        demo.ansi_output().len() < initial.len(),
        "incremental diff ({} B) must be smaller than initial full frame ({} B)",
        demo.ansi_output().len(),
        initial.len()
    );

    Ok(())
}

#[test]
fn t2_interactive_input_switches_scenes_moves_light_themes_and_resizes() -> Result<(), String> {
    let mut demo = WebDemo::new(100, 30);
    demo.toggle_pause();

    // Moving the Phong key light via keyboard changes cells even while paused.
    demo.submit_input(b"wd");
    assert!(
        demo.last_diff_cells() > 0,
        "WASD key input must move key light and repaint changed cells"
    );

    // SGR mouse click moves the key light too.
    demo.submit_input(b"\x1b[<0;35;12M");
    assert!(
        demo.last_diff_cells() > 0,
        "SGR mouse press must update interactive scene state"
    );

    // Switch through all 4 scenes via number keys and Tab.
    demo.submit_input(b"2");
    assert_eq!(
        demo.scene_index(),
        1,
        "key '2' must select SurfaceStack scene"
    );
    let scene2 = std::str::from_utf8(demo.ansi_output())
        .map_err(|err| format!("scene 2 invalid UTF-8: {err}"))?
        .to_owned();
    assert!(
        scene2.contains("SurfaceStack") || scene2.contains("Compositor"),
        "Scene 2 must label the SurfaceStack alpha compositor"
    );

    demo.submit_input(b"3");
    assert_eq!(demo.scene_index(), 2, "key '3' must select Markdown scene");
    let scene3 = std::str::from_utf8(demo.ansi_output())
        .map_err(|err| format!("scene 3 invalid UTF-8: {err}"))?
        .to_owned();
    assert!(
        scene3.contains("Markdown") && scene3.contains("│"),
        "Scene 3 must render Markdown with blockquote bar"
    );
    // Scroll Markdown down via Down arrow escape sequence.
    demo.submit_input(b"\x1b[B\x1b[B");
    assert!(
        demo.last_diff_cells() > 0,
        "Down arrow in Scene 3 must scroll Markdown content"
    );

    demo.submit_input(b"4");
    assert_eq!(
        demo.scene_index(),
        3,
        "key '4' must select Telemetry/Waveform scene"
    );
    let scene4 = std::str::from_utf8(demo.ansi_output())
        .map_err(|err| format!("scene 4 invalid UTF-8: {err}"))?
        .to_owned();
    assert!(
        scene4.contains("Telemetry") || scene4.contains("Waveform"),
        "Scene 4 must label the Telemetry/Waveform scene"
    );

    // Tab wraps back to Scene 1.
    demo.submit_input(b"\t");
    assert_eq!(
        demo.scene_index(),
        0,
        "Tab from Scene 4 must wrap to Scene 1"
    );

    // Theme cycling updates theme index and repaints.
    let theme0 = demo.theme_index();
    demo.submit_input(b"t");
    assert_ne!(demo.theme_index(), theme0, "key 't' must cycle theme");
    assert!(demo.last_diff_cells() > 0, "theme switch must repaint");

    // Diff overlay toggle ('v' = view diff, keeping 'd' free for WASD light movement).
    assert!(!demo.diff_overlay());
    demo.submit_input(b"v");
    assert!(demo.diff_overlay(), "key 'v' must toggle diff overlay on");

    // Resize updates dimensions and clamps undersized inputs safely.
    demo.resize(80, 24);
    assert_eq!(demo.size(), (80, 24));
    assert!(!demo.ansi_output().is_empty());

    demo.resize(5, 3);
    let (clamped_cols, clamped_rows) = demo.size();
    assert!(
        clamped_cols >= 20 && clamped_rows >= 10,
        "undersized resize must clamp safely, got ({clamped_cols}, {clamped_rows})"
    );
    assert!(
        !demo.ansi_output().is_empty(),
        "scene 0 must render at minimum clamped size ({clamped_cols}x{clamped_rows})"
    );
    // Switching across all 4 scenes at minimum clamped dimensions must render without panicking.
    for idx in [1, 2, 3, 0] {
        demo.set_scene(idx);
        assert!(
            !demo.ansi_output().is_empty(),
            "scene {idx} must render at minimum clamped size ({clamped_cols}x{clamped_rows})"
        );
    }

    // Empty and ignored inputs (empty bytes, unmapped key, SGR mouse release) must emit 0 ANSI bytes.
    let empty_input: Vec<u8> = vec![];
    demo.submit_input(&empty_input);
    assert!(
        demo.ansi_output().is_empty(),
        "empty input must emit 0 ANSI bytes"
    );
    demo.submit_input(b"q");
    assert!(
        demo.ansi_output().is_empty(),
        "unmapped key input must emit 0 ANSI bytes"
    );
    demo.submit_input(b"\x1b[<0;10;10m");
    assert!(
        demo.ansi_output().is_empty(),
        "mouse release must emit 0 ANSI bytes"
    );

    // Reset restores initial scene state.
    demo.submit_input(b"r");
    assert!(!demo.ansi_output().is_empty());

    Ok(())
}

#[test]
fn t3_web_bundle_is_self_contained_with_zero_cdn_assets() -> Result<(), String> {
    // Negative control for CDN detector.
    assert!(
        has_external_runtime_asset("<script src=\"https://cdn.example.com/x.js\"></script>"),
        "negative control: detector must catch external script URLs"
    );
    assert!(
        has_external_runtime_asset(
            "<link rel=\"stylesheet\" href=\"http://cdn.example.com/a.css\">"
        ),
        "negative control: detector must catch external stylesheet URLs"
    );

    let web_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or_else(|| "missing web/ parent directory".to_owned())?;

    for rel in [
        "index.html",
        "app.js",
        "style.css",
        "README.md",
        "vendor/xterm/xterm.js",
        "vendor/xterm/xterm.css",
        "vendor/xterm/LICENSE",
    ] {
        let path = web_dir.join(rel);
        assert!(
            path.is_file(),
            "required web bundle file missing: {}",
            path.display()
        );
    }

    let html = std::fs::read_to_string(web_dir.join("index.html"))
        .map_err(|err| format!("failed reading web/index.html: {err}"))?;
    assert!(
        !has_external_runtime_asset(&html),
        "web/index.html must not load runtime assets from any external CDN"
    );
    assert!(
        html.contains("./vendor/xterm/xterm.js") && html.contains("./vendor/xterm/xterm.css"),
        "web/index.html must reference vendored xterm.js and xterm.css locally"
    );

    Ok(())
}
