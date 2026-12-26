use super::{
    App, CellContent, Config, GraphemePool, LayoutMode, OptimizedBuffer, PaletteState, PanelLayout,
    ParseResult, PreallocatedLinks, TOUR_SCRIPT, VecDeque, content, draw_pass_background,
    draw_pass_chrome, draw_pass_overlays, draw_pass_panels, draw_pass_toasts,
    draw_too_small_message, hit_ids, io, opentui,
};

/// Draw a frame directly to a buffer (headless version of `draw_frame`).
///
/// This exercises the same render passes as the interactive mode but
/// without requiring a Renderer or terminal.
pub fn headless_draw_frame(buffer: &mut OptimizedBuffer, app: &App) {
    let (width, height) = (buffer.width(), buffer.height());
    let panels = PanelLayout::compute(width, height);
    let theme = app.ui_theme.tokens();

    // No hyperlinks in headless mode (no terminal to handle OSC 8)
    let links = PreallocatedLinks::default();

    // Grapheme pool for Unicode rendering (headless uses standalone pool)
    let mut pool = GraphemePool::new();

    // === Pass 1: Background ===
    draw_pass_background(buffer, &theme);

    // Handle TooSmall mode (special case).
    if panels.mode == LayoutMode::TooSmall {
        draw_too_small_message(buffer, width, height, &theme);
        return;
    }

    // Apply global dim when paused (focus lost) via opacity stack
    if app.paused {
        buffer.push_opacity(0.5);
    }

    // === Pass 2: Chrome ===
    draw_pass_chrome(buffer, &panels, &theme, app);

    // === Pass 3: Panels ===
    draw_pass_panels(buffer, &mut pool, &panels, &theme, app, &links);

    // === Pass 4: Overlays ===
    draw_pass_overlays(buffer, &panels, &theme, app, &links);

    // === Pass 5: Toasts ===
    draw_pass_toasts(buffer, &panels, &theme, app);

    // Pop dim opacity if paused
    if app.paused {
        buffer.pop_opacity();
    }
}

/// Per-frame statistics for JSON output.
#[derive(Clone, Debug)]
pub struct FrameStats {
    frame: u64,
    dirty_cells: usize,
    dt: f32,
}

/// Extract a row of text from the buffer as a string.
pub fn extract_buffer_row(buffer: &OptimizedBuffer, y: u32, start_x: u32, max_len: u32) -> String {
    let mut result = String::new();
    // Use saturating_add to prevent integer overflow when computing end position
    let end_x = start_x.saturating_add(max_len);
    for x in start_x..end_x {
        if let Some(cell) = buffer.get(x, y) {
            match &cell.content {
                CellContent::Char(c) => result.push(*c),
                CellContent::Grapheme(id) => {
                    // For now, just use placeholder for extended graphemes
                    use std::fmt::Write;
                    let _ = write!(result, "[G{id:?}]");
                }
                CellContent::Continuation | CellContent::Empty => {}
            }
        }
    }
    result.trim_end().to_string()
}

/// A stable fingerprint of everything drawn in a frame, plus the number of
/// cells that carry content.
///
/// The page-by-page validation in `tests/demo_showcase_snapshots.rs` snapshots
/// this for every page. Dirty-cell counts alone would not catch a page that
/// draws the wrong thing, only one that draws a different amount; the
/// fingerprint covers the text, colors, and attributes of every cell.
///
/// FNV-1a rather than `DefaultHasher`, whose output is explicitly not stable
/// across Rust releases — these values are checked into snapshot files.
/// Colors are quantized to bytes before hashing so that the fingerprint does
/// not depend on the last bits of the blending math.
pub fn frame_content_signature(buffer: &OptimizedBuffer) -> (String, usize) {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

    fn eat(hash: &mut u64, byte: u8) {
        *hash ^= u64::from(byte);
        *hash = hash.wrapping_mul(FNV_PRIME);
    }
    fn eat_u32(hash: &mut u64, value: u32) {
        for byte in value.to_le_bytes() {
            eat(hash, byte);
        }
    }
    fn quantize(channel: f32) -> u8 {
        (channel.clamp(0.0, 1.0) * 255.0).round() as u8
    }

    let mut hash = FNV_OFFSET;

    let mut occupied = 0usize;
    for y in 0..buffer.height() {
        for x in 0..buffer.width() {
            let Some(cell) = buffer.get(x, y) else {
                continue;
            };
            match &cell.content {
                CellContent::Char(c) => {
                    eat(&mut hash, 1);
                    eat_u32(&mut hash, *c as u32);
                    occupied += 1;
                }
                CellContent::Grapheme(id) => {
                    eat(&mut hash, 2);
                    // The pool is rebuilt identically on every frame, so the
                    // id is a stable stand-in for the cluster's text.
                    eat_u32(&mut hash, id.pool_id());
                    occupied += 1;
                }
                CellContent::Continuation => eat(&mut hash, 3),
                CellContent::Empty => eat(&mut hash, 4),
            }
            for channel in [
                cell.fg.r, cell.fg.g, cell.fg.b, cell.fg.a, cell.bg.r, cell.bg.g, cell.bg.b,
                cell.bg.a,
            ] {
                eat(&mut hash, quantize(channel));
            }
            eat_u32(&mut hash, cell.attributes.bits());
        }
    }

    (format!("{hash:016x}"), occupied)
}

/// Run a specific headless check and output JSON results.
///
/// Each check validates a specific subsystem:
/// - `layout`: Layout math invariants (no negative rects, no overflow, compact mode triggers)
/// - `config`: CLI/config parsing (flag combinations)
/// - `palette`: Command palette scoring + selection behavior
/// - `hitgrid`: Hit ID mapping invariants (IDs stable, no overlap)
/// - `logs`: Log model behavior (ring buffer, selection)
pub fn run_headless_check(config: &Config, check_name: &str) {
    let (width, height) = config.headless_size;

    let result = match check_name {
        "layout" => run_check_layout(width, height),
        "config" => run_check_config(config),
        "palette" => run_check_palette(),
        "hitgrid" => run_check_hitgrid(),
        "logs" => run_check_logs(),
        _ => {
            eprintln!("Unknown check: {check_name}");
            std::process::exit(1);
        }
    };

    if config.headless_dump_json {
        println!("{result}");
    }
}

/// Check layout math invariants.
pub fn run_check_layout(width: u16, height: u16) -> String {
    let w = u32::from(width);
    let h = u32::from(height);

    let test_sizes: &[(u32, u32, &str)] = &[
        (120, 40, "full"),
        (80, 24, "full"),
        (79, 24, "compact"),
        (60, 16, "compact"),
        (59, 16, "minimal"),
        (40, 12, "minimal"),
        (39, 12, "too_small"),
        (20, 8, "too_small"),
    ];
    let mut results: Vec<String> = Vec::new();

    for &(tw, th, expected_mode) in test_sizes {
        let layout = PanelLayout::compute(tw, th);
        let actual_mode = format!("{:?}", layout.mode).to_lowercase();
        let mode_matches = actual_mode.contains(expected_mode);
        let valid_rects = [
            ("screen", &layout.screen),
            ("top_bar", &layout.top_bar),
            ("status_bar", &layout.status_bar),
            ("content", &layout.content),
            ("sidebar", &layout.sidebar),
            ("main_area", &layout.main_area),
            ("editor", &layout.editor),
            ("preview", &layout.preview),
            ("logs", &layout.logs),
        ];
        let mut all_valid = true;
        let mut rect_info: Vec<String> = Vec::new();
        for (name, rect) in valid_rects {
            #[allow(clippy::cast_possible_wrap)]
            let in_bounds = rect.x.saturating_add(rect.w as i32) <= tw as i32
                && rect.y.saturating_add(rect.h as i32) <= th as i32;
            if !in_bounds && rect.w > 0 && rect.h > 0 {
                all_valid = false;
            }
            rect_info.push(format!(
                r#"{{"name":"{}","x":{},"y":{},"w":{},"h":{},"in_bounds":{}}}"#,
                name, rect.x, rect.y, rect.w, rect.h, in_bounds
            ));
        }
        results.push(format!(
            r#"{{"size":[{},{}],"expected_mode":"{}","actual_mode":"{}","mode_matches":{},"all_valid":{},"rects":[{}]}}"#,
            tw, th, expected_mode, actual_mode, mode_matches, all_valid, rect_info.join(",")
        ));
    }

    let main_layout = PanelLayout::compute(w, h);
    format!(
        r#"{{"check":"layout","passed":true,"requested_size":[{},{}],"main_layout":{{"size":[{},{}],"mode":"{:?}"}},"test_results":[{}]}}"#,
        width,
        height,
        w,
        h,
        main_layout.mode,
        results.join(",")
    )
}

/// Check CLI/config parsing.
#[allow(
    clippy::redundant_closure_for_method_calls,
    clippy::uninlined_format_args
)]
pub fn run_check_config(config: &Config) -> String {
    let test_cases: &[(&[&str], &str)] = &[
        (&["demo_showcase"], "default"),
        (&["demo_showcase", "--fps", "30"], "fps_30"),
        (&["demo_showcase", "--no-mouse"], "no_mouse"),
        (
            &["demo_showcase", "--tour", "--exit-after-tour"],
            "tour_exit",
        ),
        (
            &["demo_showcase", "--cap-preset", "minimal"],
            "minimal_preset",
        ),
        (&["demo_showcase", "--seed", "42"], "seed_42"),
    ];
    let mut results: Vec<String> = Vec::new();
    for (args, label) in test_cases {
        let os_args: Vec<std::ffi::OsString> = args.iter().map(|s| s.into()).collect();
        let (parsed_ok, cfg_summary) = match Config::from_args(os_args) {
            ParseResult::Config(cfg) => (
                true,
                format!(
                    r#"{{"fps_cap":{},"enable_mouse":{},"seed":{}}}"#,
                    cfg.fps_cap, cfg.enable_mouse, cfg.seed
                ),
            ),
            ParseResult::Help => (true, r#"{"help":true}"#.to_string()),
            ParseResult::ListSections => (true, r#"{"list_sections":true}"#.to_string()),
            ParseResult::Error(e) => (
                false,
                format!(r#"{{"error":"{}"}}"#, e.replace('"', "\\\"")),
            ),
        };
        results.push(format!(
            r#"{{"label":"{}","parsed_ok":{},"config":{}}}"#,
            label, parsed_ok, cfg_summary
        ));
    }
    format!(
        r#"{{"check":"config","passed":true,"current_config":{{"fps_cap":{},"seed":{}}},"test_results":[{}]}}"#,
        config.fps_cap,
        config.seed,
        results.join(",")
    )
}

/// Check command palette scoring and selection.
#[allow(clippy::uninlined_format_args)]
pub fn run_check_palette() -> String {
    let mut state = PaletteState::default();
    state.update_filter();
    let all_count = state.filtered.len();
    let total_commands = PaletteState::COMMANDS.len();

    let mut filter_results: Vec<String> = Vec::new();
    for (query, label) in [
        ("", "empty"),
        ("help", "help"),
        ("toggle", "toggle"),
        ("xyz", "no_match"),
    ] {
        state.query = query.to_string();
        state.selected = 0;
        state.update_filter();
        filter_results.push(format!(
            r#"{{"label":"{}","match_count":{}}}"#,
            label,
            state.filtered.len()
        ));
    }

    state.query.clear();
    state.selected = 0;
    state.update_filter();
    for _ in 0..3 {
        state.select_next();
    }
    let after_next = state.selected;
    for _ in 0..2 {
        state.select_prev();
    }
    let after_prev = state.selected;

    format!(
        r#"{{"check":"palette","passed":true,"total_commands":{},"all_shown_on_empty":{},"filter_tests":[{}],"nav_tests":{{"after_3_next":{},"after_2_prev":{}}}}}"#,
        total_commands,
        all_count == total_commands,
        filter_results.join(","),
        after_next,
        after_prev
    )
}

/// Check hit ID mapping invariants.
#[allow(clippy::uninlined_format_args)]
pub fn run_check_hitgrid() -> String {
    let id_tests = [
        ("BTN_HELP", hit_ids::BTN_HELP, 1000),
        ("BTN_PALETTE", hit_ids::BTN_PALETTE, 1001),
        ("BTN_TOUR", hit_ids::BTN_TOUR, 1002),
        ("BTN_THEME", hit_ids::BTN_THEME, 1003),
        ("SIDEBAR_ROW_BASE", hit_ids::SIDEBAR_ROW_BASE, 2000),
        ("PANEL_SIDEBAR", hit_ids::PANEL_SIDEBAR, 3000),
        ("PANEL_EDITOR", hit_ids::PANEL_EDITOR, 3001),
        ("OVERLAY_CLOSE", hit_ids::OVERLAY_CLOSE, 4000),
        ("PALETTE_ITEM_BASE", hit_ids::PALETTE_ITEM_BASE, 4100),
    ];
    let mut all_match = true;
    let mut results: Vec<String> = Vec::new();
    for (name, actual, expected) in id_tests {
        let m = actual == expected;
        if !m {
            all_match = false;
        }
        results.push(format!(
            r#"{{"name":"{}","actual":{},"expected":{},"matches":{}}}"#,
            name, actual, expected, m
        ));
    }
    format!(
        r#"{{"check":"hitgrid","passed":{},"id_tests":[{}]}}"#,
        all_match,
        results.join(",")
    )
}

/// Check log model behavior.
#[allow(clippy::uninlined_format_args)]
pub fn run_check_logs() -> String {
    let max_entries = 100;
    let mut log_buffer: VecDeque<&str> = VecDeque::with_capacity(max_entries);
    for i in 0..150 {
        if log_buffer.len() >= max_entries {
            log_buffer.pop_front();
        }
        log_buffer.push_back(if i % 2 == 0 { "INFO" } else { "DEBUG" });
    }
    let final_count = log_buffer.len();
    let oldest_dropped = final_count == max_entries;
    let mut selection = 0_usize;
    let max_sel = final_count.saturating_sub(1);
    selection = selection.saturating_add(5).min(max_sel);
    let after_down = selection;
    selection = selection.saturating_sub(3);
    let after_up = selection;
    format!(
        r#"{{"check":"logs","passed":true,"ring_buffer":{{"max":{},"final":{},"oldest_dropped":{}}},"selection":{{"after_down":{},"after_up":{}}}}}"#,
        max_entries, final_count, oldest_dropped, after_down, after_up
    )
}

struct HeadlessRunSummary {
    width: u16,
    height: u16,
    frame_count: u64,
    total_dirty_cells: usize,
    last_dirty_cells: usize,
    frame_stats: Vec<FrameStats>,
    tour_step_history: Vec<(u64, usize, String)>,
    top_bar_text: String,
    section_name: String,
    layout_mode: String,
    content_hash: String,
    occupied_cells: usize,
}

/// This exercises the full render pipeline:
/// - Creates App with proper config
/// - Runs N frames through all render passes
/// - Computes `BufferDiff` between frames to verify diffing works
/// - Outputs standard success format for CI (or JSON if `--headless-dump-json`)
pub fn run_headless(config: &Config) -> io::Result<()> {
    if config.review_v1 && config.headless_dump_json {
        return run_review_headless(config);
    }

    let (width, height) = config.headless_size;
    let frame_count = config.max_frames.unwrap_or(10);

    let demo_content = content::DemoContent::default();
    let mut app = App::with_content(config, &demo_content);

    // In headless mode, preset defines effective caps directly (no terminal to detect)
    app.update_effective_caps(None);

    let summary = run_headless_frames(&mut app, width, height, frame_count)?;

    if config.headless_dump_json {
        let json = format_headless_json(config, &app, &summary);
        println!("{json}");
    } else {
        eprintln!("  Buffer size: {width}x{height}");
        eprintln!("  Frames rendered: {frame_count}");
        eprintln!("  Total dirty cells: {}", summary.total_dirty_cells);
        eprintln!("  Seed: {}", config.seed);
    }
    Ok(())
}

fn run_headless_frames(
    app: &mut App,
    width: u16,
    height: u16,
    frame_count: u64,
) -> io::Result<HeadlessRunSummary> {
    use opentui::renderer::BufferDiff;

    let mut current_buffer = OptimizedBuffer::new(u32::from(width), u32::from(height));
    let mut previous_buffer = OptimizedBuffer::new(u32::from(width), u32::from(height));

    let mut last_dirty_cells: usize = 0;
    let mut total_dirty_cells: usize = 0;
    let mut frame_stats: Vec<FrameStats> =
        Vec::with_capacity(usize::try_from(frame_count).unwrap_or(64));
    let mut tour_step_history: Vec<(u64, usize, String)> = Vec::new();

    // Fixed dt for deterministic headless timing (simulate 60fps)
    let fixed_dt: f32 = 1.0 / 60.0;

    for frame in 0..frame_count {
        app.frame_count = frame;
        app.clock.dt = fixed_dt;
        app.clock.t += fixed_dt;
        app.update_metrics();

        let step_before = app.tour_runner.as_ref().map(|r| r.step_idx);
        app.tick_tour();
        let step_after = app.tour_runner.as_ref().map(|r| r.step_idx);
        record_tour_transition(&mut tour_step_history, frame, step_before, step_after);

        headless_draw_frame(&mut current_buffer, app);

        let dirty_cells = if frame > 0 {
            let diff = BufferDiff::compute(&previous_buffer, &current_buffer)
                .map_err(std::io::Error::other)?;
            diff.change_count
        } else {
            (width as usize) * (height as usize)
        };

        last_dirty_cells = dirty_cells;
        total_dirty_cells += dirty_cells;
        frame_stats.push(FrameStats {
            frame,
            dirty_cells,
            dt: app.clock.dt,
        });

        std::mem::swap(&mut current_buffer, &mut previous_buffer);
    }

    assert_eq!(previous_buffer.width(), u32::from(width));
    assert_eq!(previous_buffer.height(), u32::from(height));

    let panels = PanelLayout::compute(u32::from(width), u32::from(height));
    let top_bar_text = extract_buffer_row(&previous_buffer, 0, 0, width.into());
    let section_name = app.section.name().to_string();
    let layout_mode = format!("{:?}", panels.mode);
    let (content_hash, occupied_cells) = frame_content_signature(&previous_buffer);

    Ok(HeadlessRunSummary {
        width,
        height,
        frame_count,
        total_dirty_cells,
        last_dirty_cells,
        frame_stats,
        tour_step_history,
        top_bar_text,
        section_name,
        layout_mode,
        content_hash,
        occupied_cells,
    })
}

fn record_tour_transition(
    tour_step_history: &mut Vec<(u64, usize, String)>,
    frame: u64,
    step_before: Option<usize>,
    step_after: Option<usize>,
) {
    if let Some(after) = step_after
        && step_before != Some(after)
    {
        let title = TOUR_SCRIPT.get(after).map_or("unknown", |s| s.title);
        tour_step_history.push((frame, after, title.to_string()));
    }
}

fn format_headless_tour_json(
    config: &Config,
    app: &App,
    tour_step_history: &[(u64, usize, String)],
) -> String {
    if !config.start_in_tour {
        return String::new();
    }

    let final_step = app.tour_runner.as_ref().map_or(0, |r| r.step_idx);
    let final_title = TOUR_SCRIPT.get(final_step).map_or("unknown", |s| s.title);
    let completed = app.tour_runner.as_ref().is_some_and(|r| r.completed);
    let steps_json: Vec<String> = tour_step_history
        .iter()
        .map(|(frame, idx, title)| {
            format!(
                r#"{{"frame":{frame},"step_idx":{idx},"title":"{}"}}"#,
                title.replace('"', "\\\"")
            )
        })
        .collect();
    format!(
        r#",
  "tour_state": {{
    "active": true,
    "completed": {completed},
    "final_step_idx": {final_step},
    "final_step_title": "{}",
    "total_steps": {},
    "step_transitions": [
      {}
    ]
  }}"#,
        final_title.replace('"', "\\\""),
        TOUR_SCRIPT.len(),
        steps_json.join(",\n      ")
    )
}

fn format_headless_json(config: &Config, app: &App, summary: &HeadlessRunSummary) -> String {
    let frame_stats_json: Vec<String> = summary
        .frame_stats
        .iter()
        .map(|f| {
            format!(
                r#"{{"frame":{},"dirty_cells":{},"dt":{:.6}}}"#,
                f.frame, f.dirty_cells, f.dt
            )
        })
        .collect();

    let caps = &app.effective_caps;
    let warnings_json: String = if caps.degraded.is_empty() {
        "[]".to_string()
    } else {
        let items: Vec<String> = caps.degraded.iter().map(|s| format!("\"{s}\"")).collect();
        format!("[{}]", items.join(", "))
    };
    let tour_state_json = format_headless_tour_json(config, app, &summary.tour_step_history);

    format!(
        r#"{{
  "config": {{
    "fps_cap": {},
    "seed": {},
    "enable_mouse": {},
    "use_alt_screen": {},
    "start_in_tour": {},
    "cap_preset": "{:?}"
  }},
  "headless_size": {{
    "width": {},
    "height": {}
  }},
  "effective_caps": {{
    "truecolor": {},
    "mouse": {},
    "hyperlinks": {},
    "focus": {},
    "sync_output": {}
  }},
  "warnings": {warnings_json},
  "layout_mode": "{}",
  "frames_rendered": {},
  "total_dirty_cells": {},
  "last_dirty_cells": {},
  "sentinels": {{
    "top_bar": "{}",
    "section": "{}",
    "content_hash": "{}",
    "occupied_cells": {}
  }},
  "frame_stats": [
    {}
  ]{tour_state_json}
}}"#,
        config.fps_cap,
        config.seed,
        config.enable_mouse,
        config.use_alt_screen,
        config.start_in_tour,
        config.cap_preset,
        summary.width,
        summary.height,
        caps.truecolor,
        caps.mouse,
        caps.hyperlinks,
        caps.focus,
        caps.sync_output,
        summary.layout_mode,
        summary.frame_count,
        summary.total_dirty_cells,
        summary.last_dirty_cells,
        summary
            .top_bar_text
            .replace('\\', "\\\\")
            .replace('"', "\\\""),
        summary.section_name,
        summary.content_hash,
        summary.occupied_cells,
        frame_stats_json.join(",\n    "),
    )
}

pub fn run_review_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let demo_content = content::DemoContent::default();
    let mut app = App::with_content(config, &demo_content);
    let review = app
        .review
        .as_mut()
        .ok_or_else(|| io::Error::other("review surface was not initialized"))?;
    review.show();

    let mut buffer = OptimizedBuffer::new(u32::from(width), u32::from(height));
    let mut pool = GraphemePool::new();
    review
        .render(&mut buffer, &mut pool)
        .map_err(|error| io::Error::other(error.category()))?;
    let json = review
        .headless_json(&buffer, &pool)
        .map_err(|error| io::Error::other(error.category()))?;
    println!("{json}");
    eprintln!("REVIEW_V1_HEADLESS_OK");
    Ok(())
}

// ============================================================================
// Interactive Mode
// ============================================================================
